# pointman-herdr

The Rust node's client for [herdr](https://herdr.dev)'s socket API (herdr 0.9, protocol 22). herdr
is a server that owns terminals (workspaces, tabs, panes) and recognises coding agents in them. The
node will keep every agent session in a herdr pane, so sessions outlive node restarts and updates,
and posts are delivered into running sessions (`docs/dev/arch-prd.md`, step 3, "Sessions that
persist"). This crate is the groundwork: connect, typed calls, events, reconnects. It doesn't decide
what the node does with them.

Dependencies: tokio, serde, serde_json, thiserror, tracing. Edition 2021, Rust 1.89.

## How herdr's socket works

**Where.** Under herdr's config folder, `$XDG_CONFIG_HOME/herdr` or else `~/.config/herdr` (on macOS
too):

```text
~/.config/herdr/herdr.sock                   the default session
~/.config/herdr/sessions/<name>/herdr.sock   a named session (herdr --session <name>)
```

The CLI resolves `--session`, then `HERDR_SOCKET_PATH`, then `HERDR_SESSION`, then the default.
herdr injects `HERDR_SOCKET_PATH`, `HERDR_PANE_ID` and others into every pane, so code running in
a pane talks to *that pane's* session unless it names one. `SocketTarget::session`
names one; `SocketTarget::from_env` follows the CLI's rules (for hooks running inside a pane).
`HERDR_CONFIG_PATH` moves the config file, not the sockets. Session names are ASCII letters, digits,
`.`, `_`, `-`.

**Framing.** Newline-delimited JSON over a Unix socket. **One request per connection:** herdr reads
one line, answers one line and closes (a second pipelined request gets no answer). So the client
opens a connection per call (about 40–60 µs on this Mac) and any number can be in flight at once,
each on its own connection. Ids are still sent and checked: an answer for another id is a protocol
error.

```text
→ {"id":"mb-123-7","method":"pane.read","params":{"pane_id":"w1:p1","source":"recent_unwrapped"}}
← {"id":"mb-123-7","result":{"type":"pane_read","read":{...}}}
← {"id":"mb-123-7","error":{"code":"pane_not_found","message":"pane w1:p1 not found"}}
```

`params` is required (`{}` when empty). Every result has a `type` (`pong`, `pane_info`, `ok`, ...),
which the typed calls check. When herdr can't read the request (bad JSON, unknown method) its error
carries `"id": ""`.

**Subscriptions.** `events.subscribe` keeps its connection open: `subscription_started`, then one
event per line, `{"event": ..., "data": ...}`, until either side closes. Two naming styles share the
stream: lifecycle events use underscores and repeat the name as `data.type`
(`{"event":"pane_created","data":{"type":"pane_created","pane":{...}}}`, though you subscribe as
`pane.created`); the per-pane ones are dotted with no `type` (`pane.output_matched`,
`pane.agent_status_changed`, `pane.scroll_changed`). `Event::from_frame` maps both. Order holds
within one subscription entry, not across entries (`workspace_closed` can arrive before the same
workspace's `tab_created`), so treat events as "this changed, reread it".

**Protocol.** `ping` answers `{"type":"pong","version":"0.9.0","protocol":22,"capabilities":{...}}`.
`Client::connect` pings and refuses anything but protocol 22 and version 0.9.0 or newer
(`Error::Incompatible`); `Watch` checks again on every reconnect, since a handoff can bring a new
server.

**Restarts and handoffs.** `server.live_handoff` answers `ok` (about 140 ms), then the old server
hands its PTYs to a new process (`herdr server --handoff-import ...`) and exits. On the socket that
looks like this: every open subscription and in-flight wait gets EOF with no error frame; new
connections work again within milliseconds; pane ids and the shell's pid survive, **terminal ids
change**, and a hook-reported agent label and state are gone (the agent's name stayed). A stop or
restart looks the same from a subscription: EOF. herdr 0.9.3 also sends
`{"id":<sub id>,"error":{"code":"events_lost"}}` before closing a subscriber that fell behind.

## What's here

| Module | |
|---|---|
| `socket` | `SocketTarget` (default, named, path), `config_dir`, `validate_session_name` |
| `frame` | `encode_request`, `FrameReader` (cancel-safe line reader with a 64 MiB limit), `Frame::parse` |
| `Client` | `connect` (ping + protocol check), `connect_when_ready`, `call(method, params)` for anything, and the typed calls below |
| `events` | `Subscription`, `Event`, `EventStream` (one subscription), `Watch` (reconnects), `Notice`, `Disconnect` |
| `types` | hand-written serde types from the schema; every record keeps unknown fields in `extra`, enums have `Unrecognized` |
| `server` | `headless_command`: `herdr --session <name> server` with a clean environment |

Typed calls (method → `Client` method):

| Area | Methods |
|---|---|
| Server | `ping` → `ping`, `session.snapshot` → `session_snapshot`, `server.live_handoff` → `server_live_handoff`, `server.stop` → `server_stop` |
| Workspaces | `workspace.create/list/get/close` → `workspace_create`, `workspace_list`, `workspace_get`, `workspace_close` |
| Tabs | `tab.create/list/close` → `tab_create`, `tab_list`, `tab_close` |
| Panes | `pane.split/list/get/read/send_text/send_keys/send_input/close/wait_for_output/rename/report_agent_session/process_info` → `pane_split`, `pane_list`, `pane_get`, `pane_read`, `pane_send_text`, `pane_send_keys`, `pane_send_input` (and `pane_run`: text + Enter), `pane_close`, `pane_wait_for_output`, `pane_rename`, `pane_report_agent_session`, `pane_process_info` |
| Agents | `agent.list/get/read/rename/start/prompt/wait/explain/send_keys` → `agent_list`, `agent_get`, `agent_read`, `agent_rename`, `agent_start`, `agent_prompt`, `agent_wait`, `agent_explain`, `agent_send_keys` |
| Events | `events.subscribe` → `subscribe`, `watch`; `events.wait` → `events_wait` |

Plain calls have a 30 s client deadline; waits (`pane_wait_for_output`, `agent_wait`,
`agent_prompt` with a wait, `agent_start`, `events_wait`) get herdr's own `timeout_ms` plus 5 s,
so herdr's `timeout` error arrives first (`ClientOptions`). `Error::is_disconnect()` is true when
herdr isn't there or went away mid-call: reconnect and reread `session.snapshot`.

```rust
let herdr = Client::connect(SocketTarget::session("mb-james")?).await?;
let mut watch = herdr.watch(Subscription::lifecycle());
loop {
    match watch.next().await {
        Notice::Subscribed { .. } => { let snapshot = herdr.session_snapshot().await?; /* rebuild */ }
        Notice::Event(e) => { /* reread what e.pane_id() names */ }
        Notice::Disconnected(why) => { /* herdr restarted or handed off; Subscribed follows */ }
    }
}
```

## Tests

```sh
cd crates/pointman-herdr
cargo build
cargo test                                         # unit tests, no herdr needed
cargo clippy --all-targets -- -D warnings
cargo test --test live -- --ignored --nocapture    # live, against a real herdr (see below)
cargo run --example probe -- --session pointman-herdr-test [--roundtrip] [--bench N]
```

- **`cargo test`** (32 tests): framing (lines split across reads, CRLF, cut frames, size limit),
  socket paths, version parsing; every typed call against frames **recorded from herdr 0.9.0**
  (`tests/fixtures/recorded.jsonl`), through a stand-in socket, checking that the call sends what
  the recording sent and that its params fit the schema (`tests/fixtures/schema-params.json`,
  extracted from `herdr api schema --json`); herdr's error codes; recorded subscriptions;
  hand-written frames for `agent.start`, `agent.prompt` and `agent.explain`; unknown fields and
  states; id matching; 64 requests in flight answered out of order; disconnects and deadlines;
  the protocol check; `Watch` reconnecting, and saying so when the server comes back incompatible
  or refuses the subscription.
- **`tests/live.rs`** (ignored by default; needs herdr at `~/.local/bin/herdr` or `MB_HERDR_BIN`):
  only ever the `pointman-herdr-test` session. It starts that session's server with a clean environment
  and its own config (`/bin/sh` panes, no update checks, no agent resume), or uses it if it's
  running. Then: a workspace with env, a shell pane, `send_text` + `send_keys`, `wait_for_output`,
  `read`, an output subscription, a split, a label, a close; a hook-style `pane.report_agent` to
  exercise `agent.rename/list/wait/read` and `events.wait` without any agent CLI; round-trip
  timings; a live handoff (the watch drops and comes back, the shell pid is unchanged); closing
  the workspace; and stopping the server, also when the test fails.
- **`tests/agent_live.rs`** starts a real agent CLI, so it's ignored *and* needs
  `MB_HERDR_AGENT_KIND` (it skips without it, even under `--ignored`). Run it under supervision:
  `MB_HERDR_AGENT_KIND=claude cargo test --test agent_live -- --ignored --nocapture`. It starts the
  agent in the test session's pane, waits for idle, prompts with a wait, reads the reply, and
  explains. Not run yet.

## Measured (Apple M4 Max, macOS 26.5, herdr 0.9.0, the test session)

From the probe (release build, an idle session with one shell pane):

| Call | p50 | p90 | p99 | max |
|---|---|---|---|---|
| `ping` ×2000 | 44 µs | 49 µs | 66 µs | 134 µs |
| `pane.read`, 50 lines ×2000 | 147 µs | 158 µs | 188 µs | 279 µs |

From the live test (debug build, three runs, a pane that had just run commands):

| Call | p50 | p95 | max |
|---|---|---|---|
| `ping` ×200 | 57–88 µs | 70–103 µs | 102–110 ms (one call per run) |
| `pane.read`, 50 lines ×200 | 152–185 µs | 164–253 µs | 106–110 ms (one or two calls per run) |
| `session.snapshot` ×50 | 180–241 µs | 224–482 µs | up to 110 ms |

Other timings: connect + ping + protocol check 0.3 ms (release); `workspace.create` 3–8 ms;
`workspace.close` ~28 ms; `pane.wait_for_output` matching a command's output 0.7–110 ms after
typing it; `server.live_handoff` ~140 ms to answer, and the `Watch` back 68–78 ms later.

**Simultaneous requests cost ~100–110 ms.** herdr 0.9.0 serves one connection at a time quickly,
but when two or more arrive together all but the first wait about 110 ms (64 pings at once:
110–117 ms in total; 2 at once: 0.2–0.3 ms or 110 ms). Sequential calls stay fast with a
subscription open or a wait pending. A pane printing output adds the occasional ~110 ms stall
(1 in 500 sequential pings). Passing calls one at a time through a client-side lock didn't help
(64 calls: 113–322 ms), so the client doesn't.

## Worth knowing for the node

- **Session ids.** `pane.report_agent_session` from `herdr:claude` (an official integration's
  source) was kept: it then shows as `agent_session {source, agent, kind: "id", value}` on
  `pane.get`/`agent.list` and in a `pane_updated` event. From a custom source (`custom:mb`) it
  answers `ok` and stores nothing. Reporting agent `claude` over a pane whose occupant was another
  agent cleared that agent's name. herdr 0.9.3's docs add an optional `resume_argv` to `pane.report_agent` and
  `pane.report_agent_session` (the command that resumes the session after a herdr restart, ahead of
  herdr's built-in one; a custom agent must hold the pane through `pane.report_agent` first). That
  may answer the PRD's "resume drops launch arguments"; it isn't wrapped or tried here.
- **Agent names** must match `[a-z][a-z0-9_-]{0,31}`: `scene · #649` is refused
  (`invalid_agent_name`). The board's display name has to go elsewhere (`pane.rename` takes any
  label, e.g. `Board agent @scene · messages arrive here`; `pane.report_metadata` has
  `display_agent`). Names follow the occupant and must be unique; `scene` is taken until cleared.
- **Agent state** comes from herdr's integrations or hooks (`pane.report_agent` with
  `idle/working/blocked`) and screen detection; `agent.wait` and `events.wait` wait on it
  server-side. `events.wait` serves only `pane_agent_status_changed` in 0.9.0
  (`unsupported_event_wait_match` otherwise). `agent.prompt` refuses a pane whose agent was only
  reported by a hook (`agent_not_ready: not an active named agent`): it wants an agent herdr
  started or detected. It refuses a blocked agent with `agent_blocked` before typing.
- **Typing into a new pane** right after `workspace.create` works, but the text can echo before the
  shell's first prompt. Wait for the prompt (`pane_wait_for_output` with `\$\s*$`) before typing
  where it matters; `agent.start` requires the shell to be at its prompt.
- **A pane whose shell exits** is removed: `pane_exited`, with no `pane_closed`.
- **`pane.wait_for_output` and output subscriptions** report `source: recent_unwrapped` even when
  asked for `recent`, and an output subscription fired once.
- **Starting a session's server**: `herdr --session <name> server` runs headless in the foreground,
  no TTY needed. It hands its environment to every pane, so start it clean
  (`server::headless_command`); after a handoff the new server is a detached daemon
  (`detached_server_daemon: true`). `[terminal] default_shell` and `shell_mode = "non_login"` give
  panes a plain shell.
- herdr 0.9.3 docs (installed: 0.9.0) also say a subscription naming a missing pane is rejected
  whole and the connection closed; `Watch` reports a refused resubscribe once as
  `Disconnected(Error)`, so keep per-pane subscriptions out of a `Watch`.
