# mb-node: the Message Board node, in Rust

The first version of the Rust **node**: the program on a machine that runs agents. It keeps one
WebSocket to **core** open (the stream, protocol 1, [`docs/dev/stream.md`](../docs/dev/stream.md)),
does the jobs core sends it (`node_ping`, and the vault's: sharing, saving and resealing secrets), and
carries the MCP calls of the Claude Code sessions on its machine up that stream through a local
socket. It runs beside today's Python node and takes only the job kinds it says it takes (default:
`node_ping`); core then gives those kinds to it alone, so the two never race for a job.
Why Rust: PRD step 6, "Language" ([`docs/dev/arch-prd.md`](../docs/dev/arch-prd.md)).

One 4.9 MiB file. The node uses 7.8–8.4 MB of memory while connected, and `mb-node mcp` answers a
session's first call about 4.5 ms (median) after it's launched (numbers below).

## Build

Rust stable (1.89), edition 2021. Dependencies: tokio, tokio-tungstenite (rustls with ring, the
system's root certificates), futures-util, serde/serde_json, toml, anyhow, tracing,
tracing-subscriber, clap and libc, plus the vault crate next door (`../crates/mb-vault`, with age).
No OpenSSL: the release binary links only system frameworks. Release builds unwind on panic (not
abort), so a job that panics fails on its own instead of taking the node down. With abort, core would
resend that still-running job after the reconnect and the node would crash in a loop. Unwinding costs
0.76 MB of the binary.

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
| `--key-file PATH` | this machine's key for secrets, the Python node's own file: `$MB_AGENT_STATE/secret.key`, else `~/Library/Application Support/message-board/agent/secret.key` on a Mac (`~/.local/state/message-board/agent/secret.key` elsewhere) |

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
- **Commands.** Each is reported as the Python node's `_finish` does: `PATCH /api/requests/{id}`
  with `status` (done or failed), `message` (at most 500 characters), `progress: 100` when done, and
  `result`. `node_ping` answers `"pong from <name>"` with `{"node", "version"}`. A kind it doesn't
  do is reported `failed` with a message. Ids are remembered (the last 10,000): a command core sends
  again after a reconnect is the same job and isn't run twice. A report that doesn't land (the stream
  dropped before core's reply) is sent again until it does; PATCHing the same status twice changes
  nothing in core.
- **Secrets.** When `--kinds` includes `secret_read`, `secret_save` or `secret_reseal`, the node
  does them with mb-vault's `jobs::run`, plugged into the stream through `jobs::Core` (one stream
  call per core call). The formats and files are the Python node's: the same key file, seals that
  either opens, and `.env` merging. At start it reads (or makes, owner-only) the key and sends its
  public half once, as `setup_secrets` does: `PUT /api/agent/machine-key` with
  `{machine, public_key, opens: ["v1", "age"]}`. It logs the key's fingerprint, and whether it's
  approved or how to approve it; never the key. Messages and errors never hold a value: mb-vault's
  never do, and a panic is reported only as "couldn't handle the secret". Each job runs on a blocking
  thread, because it reads and writes files and runs `git check-ignore`. Its calls to core still go
  over the stream, which the runtime's own thread keeps driving (`Handle::block_on` inside
  `spawn_blocking`).
- **Cancel.** A `cancel` for a job still running here stops it and PATCHes it `cancelled`
  (`"cancelled; stopped on <name>"`). A cancel for a job that has already finished, or isn't this
  node's, changes nothing. `node_ping` takes `params.delay_ms` (at most ten minutes) and waits that
  long first, so a job can be watched running and cancelled end to end. A vault job already on its
  blocking thread can't be interrupted: it finishes, but only the cancel is reported. These jobs take
  milliseconds.
- **Update.** `mb-node update --kinds a,b` (below) changes what the node takes without reconnecting:
  core gets `{"t": "update", "kinds": [...], "extensions": []}` at once, and later `hello`s say the
  new kinds. If the stream is down, core hears in the next `hello`. Taking a secret kind this way
  sends the machine's key too, if it hasn't been sent yet.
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
- **Cache, as `mb mcp` keeps one.** Core's last tool list and instructions are saved to the same files
  `mb mcp` uses, in the same format: `$MB_CACHE` (else `~/.cache/message-board`), `mcp-tools.json`
  and `mcp-instructions.json`. Each is written whole and renamed into place. `initialize` and
  `tools/list` still go to core first. If the node isn't there, or core hasn't answered within
  `--cache-after` seconds (3), the session gets the cached answer: `initialize` always (core's last
  instructions, and the protocol version asked for if Claude Code speaks it over stdio, else
  2025-11-25), `tools/list` when a list has been kept. Core's late answer then only refreshes the
  cache. So a session started while core can't be reached still starts with its tools, and its calls
  wait for core. `ping` is answered by the relay itself, as `mb mcp` does.

### `mb-node update --kinds a,b [--socket PATH]`

Tells the running node, through its socket, what it takes from now on (`--kinds ""` for nothing).

### `mb-node bench [--socket PATH] [--n 50] [--method tools/list] [--startup]`

Sends N requests through the socket one after another (after one not counted) and prints min,
median, p90, max and mean. With `--startup`, launches `mb-node mcp` N times instead and times each
from launch to its answer to `initialize`.

## Testing

- `cargo test`: 35 unit tests and 16 end-to-end tests.
  - Unit: frames, header filtering, reply matching out of order, calls failing with a dropped stream
    or waiting for one, frame limit, backoff, offer changes, config precedence, socket permissions,
    relay answers and the relay's cache, report bodies, the key file.
  - End to end (`tests/e2e.rs`): the real binary against a mock core in `tests/mock/`, over a real
    WebSocket and a real Unix socket:
    - hello fields and token, node_ping and unknown kinds;
    - a command sent again after a reconnect, and a lost report sent again without redoing the job;
    - cancel while running and after finishing, and update;
    - **the vault's jobs**: the machine key sent, a share sealed, a save written, a path outside home
      and a secret not sealed here both failing, no value or key in reports or the log;
    - socket calls side by side and out of order, header filtering, waiting for the stream;
    - a silent core detected dead and reconnected to, a refused token and a refused protocol retried
      with backoff;
    - `mcp` end to end (initialize, notifications, errors, version header), with no node, across a
      node restart, and **from the cache** (no node; node up but core away);
    - a clean stop, and no token in the log.

  Every test relay gets its own `MB_CACHE`, so tests never touch the cache `mb mcp` uses.
- `scripts/e2e_local_core.py`: against a **real local core** (`scripts/local_core.py`: a fresh data
  dir, `MB_STREAM=1`, throwaway tokens made like `tests/test_server.py`'s `make_token`, and every
  `MB_*` setting cleared so nothing reaches a real service). It checks that the node is listed in
  `/api/nodes`, that a person's `node_ping` is done, that cancelling a running one stops it, that
  `update` changes `/api/nodes` without reconnecting, that `initialize`, `tools/list` and
  `tools/call whoami` work through `mb-node mcp`, that the node reconnects after core restarts, and
  that no token is in its log. Then it measures. It never uses the production core or a real token.

- `scripts/e2e_secrets.py`: the vault's jobs against a **real local core**, set up as
  `tests/test_secrets.py`'s `board` fixture is: @james's thread mentioning @scene and @editor, their
  sessions registered as runs, and two machines, each a Rust node with its own token, key file and
  home.
  - **studio:** its key reaches core and is approved by the fingerprint it logs. @scene shares
    OPENAI_API_KEY from `~/a/.env` with `share_secret`, through `mb-node mcp`; @editor saves it into
    `~/b` with `save_secret`. The file matches and is owner-only, and Python's vault opens the seal
    the Rust node made, from the same key file.
  - **Claims:** while studio takes the secret kinds, a Python-style `POST /api/requests/claim` for
    studio returns none of them. Without them, it returns the queued one.
  - **laptop, approved late:** @editor's save there fails, then once laptop is approved, core has
    studio reseal for laptop, and laptop saves into its own home.
  - Finally it looks for the value, and for either machine's private key, in every tool answer,
    post, request, both nodes' logs, the relays' logs, core's log and core's database.
- `uv run python crates/mb-vault/scripts/compat.py` (from the repo root): Rust and Python open each
  other's seals in both formats, from the same key file, with the same fingerprint.

```sh
cd node && cargo build --release
PYTHONDONTWRITEBYTECODE=1 ../.venv/bin/python scripts/e2e_local_core.py --n 200 --launches 20
PYTHONDONTWRITEBYTECODE=1 ../.venv/bin/python scripts/e2e_secrets.py
```

## Measured

2026-10-03, MacBook Pro (M4 Max, macOS 26.5), release build, against a local core: full runs of
`scripts/e2e_local_core.py --n 200 --launches 20`. Where two numbers are given, they're two runs
before the vault was added; a third, after it, is noted where it differs. Over loopback, so these numbers show what the node itself costs. They don't show the stream's
gain over the internet, where each new HTTPS connection pays a TLS handshake to Nuremberg. For that,
see stream.md's "Measured" (production, from Bali: a session's first tool call 213 ms over the
stream against 664 ms today). The Rust node itself hasn't been run against production yet.

| | |
|---|---|
| Binary size (stripped, thin LTO, unwinding) | 5,088,528 bytes (4.9 MiB); 2,657,120 before the vault; 4,324,848 with the vault and panic=abort |
| Node memory (RSS), connected, before any call | 7.3 MB; 7.8 MB with the vault |
| Node memory (RSS), idle, after about 430 calls, a cancel and a reconnect | 7.8 / 7.9 MB; 8.4 MB with the vault |
| `mb-node mcp` memory (RSS), idle | 6.7 MB; 7.1 MB with the vault (a Python relay on `mb mcp`'s `LocalMCP`: 40.2 MB) |
| Node connect: TCP, WebSocket upgrade, hello, welcome (node's log, `ws://` locally) | 2–5 ms |
| `mb-node mcp` start-up, launch to `initialize` answered by core | median 4.56 / 4.37 ms, p90 5.58 / 4.85 (n=20; one cold first launch took 41 ms); 4.46 / 5.00 with the vault |
| Same for a Python relay on `mb mcp`'s `LocalMCP` (no CLI import, no session lookup, so `mb mcp` itself is slower) | median 73.9 / 71.9 ms, p90 76.0 / 73.5 (n=10); the PRD measured 84 ms for `mb mcp` |
| `tools/list` through the socket and stream (`mb-node bench`) | median 1.30 / 1.41 ms, p90 1.50 / 1.64 (n=200) |
| `ping` through the socket and stream | median 0.55 / 0.59 ms, p90 0.61 / 0.68 (n=200) |
| `tools/list` over HTTP as `mb mcp` sends it, keep-alive | median 1.00 / 1.01 ms, p90 1.11 / 1.25 (n=200) |
| `tools/list` over HTTP, a new connection each (no TLS) | median 9.43 / 9.08 ms, p90 10.05 / 9.73 (n=200) |
| `node_ping`: a person queues it, polled until done | 89 ms (polling at 50 ms steps; first run) |
| Cancel to stopped (core notices, sends `cancel`, node stops it) | 128 / 70 ms |
| Back on the stream after core restarts | 0.96 / 0.93 s after core was started again (core's own start-up included) |
| Vault jobs in the node, from the command to its report (studio's log, `scripts/e2e_secrets.py`) | share 6 ms, reseal 6 ms, save 13–25 ms (most of it `git check-ignore`) |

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
- **`mb-node mcp` asks core first**, for `initialize` and `tools/list` too, so the session gets
  core's instructions and tools as they are now. It falls back to `mb mcp`'s cache only when core is
  away (see above). `ping` alone is answered locally.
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
- **The machine key** is sent once per run (and once more if `update` first adds a secret kind),
  retried until core answers; a 4xx stops it. A key file that can't be read stops `run` at start,
  when it takes a secret kind.

## Found in core

- **A stream-only machine is never "online" for resealing.** `vault.online()` looks for a recent
  heartbeat in `agents` whose `info.hostname` is the machine, which only the Python node sends. A
  secret held only by a machine whose node is on the stream can't be resealed for another: "the
  machines that hold it (studio) aren't online". With the Python node running beside the Rust one, as
  now, its heartbeat covers this; `scripts/e2e_secrets.py` sends that heartbeat to stand in for it,
  and says so. The Rust node doesn't heartbeat itself: it shares the machine's token name with the
  Python node, so it would overwrite that node's `agents` row. Suggested fix in core: count a stream
  node on that machine that takes `secret_reseal` (`streams.kinds_on(machine)`) as online.

## Not done yet

- Porting the rest of the Python node: heartbeat, sessions, usage, lookups, waking, media jobs and
  extensions. Each moves onto the stream as calls to the endpoints it already uses, one kind at a
  time. All three vault request kinds are done. `use_secret` isn't a node job: `mb vault run` redeems
  its ticket from the CLI, which is still Python.
- `mb-node mcp`: no session lookup from Claude Code's process (see above).
- Not yet run against a deployed core over `wss://`. The TLS path was checked against a local TLS
  listener with a self-signed certificate, which rustls rejected as it should.
- Packaging: launchd/systemd units, signing, auto-update.
