# pointman: the Pointman node and command line, in Rust

The first version of the Rust **node**: the program on a machine that runs agents. It keeps one
WebSocket to **core** open (the stream, protocol 1, [`docs/dev/stream.md`](../docs/dev/stream.md)),
does the jobs core sends it (`node_ping`, and the vault's: sharing, saving and resealing secrets),
carries the MCP calls of the Claude Code sessions on its machine up that stream through a local
socket. It keeps **resident sessions**: agents living in interactive Claude Code sessions inside a
herdr session of its own ([`docs/dev/sessions.md`](../docs/dev/sessions.md)). Core wakes them
through it (`agent.wake`, `agent.prompt`, `agent.stop`), within an allowlist only the node's own
config sets. It runs beside today's Python node and takes only the job kinds it says it takes
(default: `node_ping`); core then gives those kinds to it alone, so the two never race for a job.
Why Rust: PRD step 6, "Language" ([`docs/dev/arch-prd.md`](../docs/dev/arch-prd.md)).

It's also the **command line** (MB-114; James, thread 2255 [2919]: "Rust, grown from pointman-node"): the
binary is `pointman`, and the commands that act on the board call core's /v1 (below). Installed as
`pointman-node` (packaging/install-macos.sh still does), it takes pointman-node's commands as before: `run`,
`mcp`, `update`, `allow`, `bench` and `session-exec` stay at the top, hidden from the help.

One 6.2 MiB file (5.5 before the command line's HTTP client). The node uses 7.8–8.4 MB of memory while connected, and `pointman-node mcp` answers a
session's first call about 4.5 ms (median) after it's launched (numbers below).

## Build

Rust stable (1.89), edition 2021. Dependencies: tokio, tokio-tungstenite (rustls with ring, the
system's root certificates), futures-util, serde/serde_json, toml, anyhow, tracing,
tracing-subscriber, clap and libc, plus two crates next door: the vault (`../crates/pointman-vault`, with
age) and herdr's client (`../crates/pointman-herdr`).
No OpenSSL: the release binary links only system frameworks. Release builds unwind on panic (not
abort), so a job that panics fails on its own instead of taking the node down. With abort, core would
resend that still-running job after the reconnect and the node would crash in a loop. Unwinding costs
0.76 MB of the binary.

```sh
cd node
cargo build --release          # target/release/pointman
cargo test                     # unit tests, end to end against a mock core, the CLI against a stand-in
cargo clippy --all-targets -- -D warnings
```

## The command line

```text
pointman node run | allow             the node (pointman-node's `run` and `allow`, below)
pointman init [--node N] [--trust-device FP]   a new node here: agent.toml, your first device, its service, its key
pointman node service install | remove   the Rust node's background service (launchd, systemd)
pointman agents add | list | remove   the agents this node wakes (wake.toml)
pointman grant | revoke <name> <agent…>   an extension or MCP server for agents (as you)
pointman spawn | despawn NAME …       /spawn and /despawn, as you; an agent that runs here opens here
pointman status [--nodes N,…|all]     core and this node (or those named, or every one)
pointman restart                      this machine's node services, Python's and Rust's
pointman run                          the node (`node run`); with the Python node's flags, that one
pointman nodes | integrations         the workspace's nodes and integrations, as you (your token)
pointman machine list | rename | approve | reject | fingerprint   machines and their keys for secrets
pointman member list | add | remove   people and agents on the board, as you (your token)
pointman post '#channel' text…        a post, as this machine or --token's member; no text: stdin
pointman health [show|check|fix]      every node's health, as you (your token)
pointman vault run TICKET -- cmd …    a vault secret for one command (a ticket from use_secret)
pointman mcp                          one session's MCP server (`pointman-node mcp`, below)
pointman <anything else>              the Python `mb`, with the same arguments, until it moves here
```

- **Settings** are agent.toml's (`server`, `token`, `name`): `$POINTMAN_AGENT_CONFIG`
  (or `MB_`), else `~/.config/pointman/agent.toml`. They behave as `mb`'s do, with the same
  output.
- **Acting as you:** a command that acts as you (secrets, `add` where core does the work, …) is approved on
  your device first: this node asks core for the card, and only that command's calls, for 2 minutes, go
  through it. No token of yours is kept on the machine (src/approvals.rs; docs/dev/cli.md, "Acting as you").
- **Calls** go through `cli/api.rs`: blocking (ureq), on the node's own rustls with ring and the
  system's root certificates. A call that couldn't connect is tried again, and so is a GET after a
  5xx. Anything else that reached core is never sent twice by itself, so a post can't land twice.
  Core's error (`{"error": {"message"}}`, or `detail`) is what the command says.
- **Every path it calls is in `api::PATHS`.** Debug builds assert each call is listed, and core's
  tests/test_rust_cli.py checks that core serves each one with that method. A new call goes in the
  list, or the tests fail.
- **`vault run`** checks the machine's key is there before redeeming the one-use ticket, so a
  machine without one never spends it. Variables are set for the command only. A whole file goes in
  a new folder only you can enter (0700, the file 0600), named in `$MB_SECRET_FILE` (or
  `--file-var`), and removed afterwards. The command's exit code is pointman's.
- **Setup and sessions** (P2 of docs/dev/rust-cli-switch.md, `cli/setup.rs`) print what the Python
  ones print. Their old names (`node setup`, `agent init`, `node open`, `node agents`, `node status`,
  `node restart`, `node run`) still work, and say their new one at a terminal. `run` with the Python
  node's own flags (`--takeover`, `--once`, `--no-dailies`, `--since`, `-v`) is the Python node, as its
  launchd job ran it. `init` and `node service install` set up the Rust node's service instead (MB-283), as
  node/packaging's installers do with `--alone`: the Python node's job or unit is stopped and kept as
  `.off`, and agent.toml's `moved` goes. launchctl, systemctl, scutil and loginctl go through
  `setup::Machine`, which tests fake.
- **The rest** (`node add|remove|list|update`, `push`, `sync`,
  `projects`, `pair`, `core …`) runs `mb` (`$POINTMAN_PYTHON_CLI`, else `mb` on
  PATH) in its place, until each moves here.

## Subcommands (pointman-node's)

### `pointman-node run`: connect, stay connected

```sh
pointman-node run                                    # server, token, name from agent.toml
pointman-node run --name studio-rs                   # beside the Python node: same machine, its own name
pointman-node run --server http://127.0.0.1:8765 --token-file /tmp/node.token --name localnode --socket /tmp/n.sock
```

| Flag | Default |
|---|---|
| `--config PATH` | `$MB_AGENT_CONFIG`, else `~/.config/pointman/agent.toml` (only `server`, `token` and `name` are read) |
| `--server URL` | the config's `server` (`https://` becomes `wss://…/v1/stream`, `http://` becomes `ws://`) |
| `--token-file PATH` | the config's `token` |
| `--name NAME` | the config's `name`, else this computer's name |
| `--machine NAME` | the config's `name`, else this computer's name (see "Decisions" below) |
| `--kinds a,b` | `node_ping`; `all` is every kind this build takes, which the service runs with, so a new kind reaches the node with its build |
| `--socket PATH` | `~/.local/state/message-board/node.sock` |
| `--herdr-session NAME` | `board`: the herdr session resident agents live in. Never herdr's default session; `default` is refused |
| `--herdr-bin PATH` | `$MB_HERDR_BIN`, else `~/.local/bin/herdr`, else `herdr` |
| `--herdr-config PATH` | herdr's own config; given, it's the config of the session's server when the node starts it |
| `--allow-file PATH` | `~/.config/pointman/node-allow.toml`: the folders core may run agents in, and more (below) |
| `--claude-bin PATH` | `claude` on PATH, else `/opt/homebrew/bin/claude`, `~/.local/bin/claude`, `/usr/local/bin/claude`, `~/.claude/local/claude` |
| `--claude-json PATH`, `--agents-dir PATH` (hidden; for tests) | `~/.claude.json`, `~/.config/pointman/agents`: where agents' board tokens are looked up |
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
- **Commands.** Each is reported as the Python node's `_finish` does: `PATCH /v1/node/requests/{id}`
  with `status` (done or failed), `message` (at most 500 characters), `progress: 100` when done, and
  `result`. `node_ping` answers `"pong from <name>"` with `{"node", "version"}`. **Only the kinds
  the node declared run** (`--kinds`, or its last `update`): a command of any other kind is reported
  `failed` ("this node doesn't take … jobs") and nothing of it runs, so a node started with
  `node_ping` alone never runs `secret_read` because core asked. Ids are remembered (the last 10,000): a command core sends
  again after a reconnect is the same job and isn't run twice. A report that doesn't land (the stream
  dropped before core's reply) is sent again until it does; PATCHing the same status twice changes
  nothing in core.
- **Secrets.** When `--kinds` includes `secret_read`, `secret_save` or `secret_reseal`, the node
  does them with pointman-vault's `jobs::run`, plugged into the stream through `jobs::Core` (one stream
  call per core call). The formats and files are the Python node's: the same key file, seals that
  either opens, and `.env` merging. At start it reads (or makes, owner-only) the key and sends its
  public half once, as `setup_secrets` does: `PUT /v1/node/agent/machine-key` with
  `{machine, public_key, opens: ["v1", "age"]}`. It logs the key's fingerprint, and whether it's
  approved or how to approve it; never the key. Messages and errors never hold a value: pointman-vault's
  never do, and a panic is reported only as "couldn't handle the secret". Each job runs on a blocking
  thread, because it reads and writes files and runs `git check-ignore`. Its calls to core still go
  over the stream, which the runtime's own thread keeps driving (`Handle::block_on` inside
  `spawn_blocking`). pointman-vault's own rules hold whatever a payload or a session says:
  - A secret is never read from or written into `~/.ssh`, `~/Library` (all of it, the machine key's
    folder included), `~/.config/pointman`, `~/.local/state/message-board`, `~/.claude`,
    `~/.claude.json` or the shell's start-up files. This is checked after symlinks and without
    regard to case.
  - A whole-file secret's name is only a base name: not empty, `.` or `..`, and no `/` or `\`.
  - A `.env` value with a line break, or a variable name that isn't one, is refused when read and
    when written.
- **Cancel.** A `cancel` for a job still running here stops it and PATCHes it `cancelled`
  (`"cancelled; stopped on <name>"`). A cancel for a job that has already finished, or isn't this
  node's, changes nothing. `node_ping` takes `params.delay_ms` (at most ten minutes) and waits that
  long first, so a job can be watched running and cancelled end to end. A vault job already on its
  blocking thread can't be interrupted: it finishes, but only the cancel is reported. These jobs take
  milliseconds.
- **Update.** `pointman-node update --kinds a,b` (below) changes what the node takes without reconnecting:
  core gets `{"t": "update", "kinds": [...], "extensions": [...]}` at once, and later `hello`s say the
  new kinds. The list stands in for `run --kinds`: what `--reports` and the node's extensions add stays,
  and the extensions' later offers start from it. If the stream is down, core hears in the next `hello`. Taking a secret kind this way
  sends the machine's key too, if it hasn't been sent yet.
- **Liveness.** Pings every `welcome.ping` seconds (20), kept within 5–120 s whatever core asks:
  core can't make the node flood it, or stop noticing a dead stream. Anything at all from core (a frame, a ping,
  a pong) resets a deadline of three ping intervals (60 s); when it passes, the stream is treated as
  dead and closed. A write that can't finish within that deadline counts as dead too. Core's own
  pings are answered by tungstenite.
- **Reconnect.** Exponential backoff with jitter: each delay is half the step plus a random part of
  the other half, steps 0.5, 1, 2, 4 … capped at 30 s, back to the start after a `welcome`.
- **Local socket.** Owner-only: bound inside a fresh 0700 folder, made 0600 there, then moved into
  place, so no other user can ever connect, and the process-wide umask is never touched (its
  directory is made 0700 if it has to be). A stale socket from an earlier run is removed; if another
  node is listening on it, `run` refuses to start. Each
  connection carries JSON lines `{"id", "headers", "body"}`, any number in flight, answered as they
  finish with `{"id", "status", "body"}`. Each becomes a `call` `POST /mcp`. Header names are
  lower-cased and only the ones stream.md allows are passed on. When the node itself has no answer
  from core, the line says why: `{"id", "status": 503|502|504|413, "body": null, "error": "…"}`.
  A line with `"update": {"kinds": [...]}` instead of a body changes what the node takes. **An MCP
  call without its own `authorization`** is refused here (status 401, with a JSON-RPC error for a
  request): core would otherwise take it as the node's own, so a relay without `MB_TOKEN` can't act
  as the node.
- **Logs** go to stderr (`MB_NODE_LOG=debug|info|warn|…`; `run` defaults to info). They give
  methods, paths, statuses and timings; never tokens, headers or bodies.

### Resident sessions (docs/dev/sessions.md): ops on the socket

A socket line with an `op` is a request to the node itself. The answer is `{"id", "ok": true, ...}`,
or `{"id", "error": "..."}`, which never holds a token or a prompt's text.

| op | Params | Answer |
|---|---|---|
| `session.start` | `handle`, `thread`, `folder`, `argv`, `env`, `label` | `{ok, pane, state}`; `existing: true` if that session is already open |
| `session.status` | `handle`, `thread` | `{ok, pane, state}`: `working`, `idle`, `blocked`, `exited` or `missing` |
| `session.prompt` | `handle`, `thread`, `text` | `{ok, state}` |
| `session.stop` | `handle`, `thread` | `{ok}` |
| `session.list` | | `{ok, sessions: [{handle, thread, pane, state, since}]}` |
| `session.report` | `report` | `{ok, applied}`: a Claude Code hook's report (`pointman hook`, below) |

- **Where.** A herdr session of the node's own (`--herdr-session`, `board`). It's started headless
  (`herdr --session board server`, with a clean environment, in its own process group so it outlives
  the node) when the first session starts, and never just to answer a question. One workspace per
  agent, labelled `@handle`, and one tab per thread, labelled `@handle · #thread`. The pane carries
  the `label` you give, and herdr's agent is named `handle-thread`. Handles must fit herdr's agent
  names, `[a-z][a-z0-9_-]{0,31}`.
- **Finding them again.** The tab labels are the map: a node that starts while its herdr session is
  running reads `session.snapshot` and finds every `@handle · #thread` tab. Every op rereads the
  snapshot (about 0.2–1.5 ms), so handoffs (new terminal ids, same panes) and people moving things
  around in herdr don't confuse it. `since` is when this node started the session, or, for one it
  found, when the session's process started (`ps`).
- **Starting.** The node writes `{argv, env, folder}` to an owner-only launch file
  (`<socket dir>/launch/`) and types ` pointman-node session-exec <file>` into the tab's shell. That reads
  and deletes the file, then becomes `argv` (exec) in `folder` with `env` added. So the prompt and
  any token never appear on a command line, in shell history or in a log. The pane's process is
  `claude` itself (herdr recognises it), and James's `claude` shell function never runs. A launch
  file nobody reads is deleted after 60 s.
- **Questions at start are never answered.**
  - The node watches the screen while the agent starts. Claude Code's trust dialog is recognised
    word for word: its title "Accessing workspace:", its question "Quick safety check: Is this a
    project you created or one you trust?", and its options "Yes, I trust this folder" / "No, exit".
    The wording is from the 2.1.284 binary. That session is answered `blocked` with
    `"question": "trust this folder"`, and nothing is pressed.
  - The dialog focuses "No, exit" first, and can say the folder pre-approves tools, so an automatic
    yes would be wrong twice. Any other question blocked for 2 s is answered `blocked` too.
  - It stops watching once the session's hooks report (below), else (a session without them) once herdr
    says working, idle or done, after herdr has shown the agent for 2 s with no question (a first turn
    under way), or after 15 s. A session whose hooks say it's blocked then is asking something in its
    first turn, not at start: it isn't put away.
- **State.** `exited` when the pane's shell is back in the foreground (`pane.process_info`). herdr's
  agent status alone isn't enough: after Claude Code exited it still said `idle`. Otherwise what the
  session's Claude Code hooks said last (`status.rs`): working, idle, blocked. A session that has never
  reported (started before hooks) takes herdr's status: working, idle (idle or done), blocked; while
  herdr hasn't classified a running agent it's `working` (Claude Code's first turn finished before herdr
  gave any status but `unknown`). `missing` when there's no tab for that handle and thread.
- **Claude Code's hooks** (`hooks.rs`, `status.rs`; docs/dev/sessions.md has the events). Every Claude
  session the node starts gets them in its `--settings`: `'<this binary>' hook [--socket S] <Event> ||
  true` for SessionStart, UserPromptSubmit, PermissionRequest, PostToolUse and PostToolUseFailure (async),
  Notification, Stop, StopFailure and SessionEnd (`--socket` only when the node's isn't the default). The
  hook sends `session.report` and exits 0 within a second, printing nothing. The node keeps each session's
  state by its id (`<socket dir>/status.json`), tells herdr (`pane.report_agent`, source `pointman`, agent
  `claude`; `pane.release_agent` at SessionEnd), and raises agents' records (`sessions/<handle>/…`) through
  `needlink.rs`. `pointman hook install|remove|status` puts them in (or takes them out of)
  `~/.claude/settings.json` for a person's own sessions, merged with the hooks already there.
- **Prompting.** Only through herdr's `agent.prompt`, which works for a `claude` herdr recognised:
  one submission, a bracketed paste so several lines go in as one message, and Claude Code queues it
  while it works.
  - Nothing is typed into a pane herdr won't prompt: the prompt fails.
  - Refused before anything is sent: text whose first non-space character is `!`, `/` or `#` (a
    shell command, a slash command, a memory in Claude Code); text in a session that's `blocked`,
    `exited` or `missing`.
  - Control characters are taken out, newlines and tabs apart.
  - It holds the handle's lock, the same one start and stop hold, and just before sending it checks
    that the pane's foreground is still the agent, not its shell.
  - The answer's state is read after the prompt (working once it's taken).
- **Stopping.** Ctrl-C up to three times (Claude Code: the first ends a turn, then "Press Ctrl-C again
  to exit") until the shell is back, then the tab is closed. The conversation was saved as it went,
  so `claude --resume <id>` picks it up; the waker passes that in `argv` next time. The last tab
  closing closes the agent's workspace.
- **Logs** give the handle, thread, pane, state, how a prompt went in, and its length; never argv,
  env or the text. herdr's error messages are left out of answers (only the method and code), in
  case one echoes what was sent.

### Core wakes resident agents: `agent.wake`, `agent.prompt`, `agent.stop`

The node's half of PRD step 2 (docs/dev/sessions.md, "Next: core wakes resident agents"). Taken when
`--kinds` lists them, and done through the sessions above.

- **The allowlist is the node's own, never core's** (`--allow-file`,
  `~/.config/pointman/node-allow.toml`):

  ```toml
  folders = ["/Users/james/Documents/youtube"]   # roots: a wake's folder must be inside one
  ```

  - It's read for every wake, so an edit counts at once. Missing or empty, every wake is refused.
  - A wake's folder must resolve, after `~` and symlinks, inside an allowed root (compared by path
    component, so `agents2` isn't inside `agents`). A link out of a root resolves outside it and is
    refused. So is a folder that doesn't exist here.
  - `pointman allow --folder <path>` adds a root, resolved. If there's no file yet, it makes one,
    owner-only.
- **Clients aren't in it** (James, thread 10399 [10869]): a wake runs on any client installed here
  (`src/clients.rs`): the claude `--claude-bin` names, the person's own (PATH, Homebrew, `~/.local/bin`,
  Claude's own installer), else the node's copy from `pm add codex` (npm's package in
  `~/.local/share/message-board/clients/<name>`). One that isn't installed is refused with
  `pm add <client> --nodes <machine>`. The node tells core which it has in its hello and updates
  (`clients`), so core refuses those spawns and wakes itself. An old `clients = [...]` does nothing,
  and the node's log and `pointman allow` say so.
- **argv is built here, from checked fields only**, as `wake.py`'s `start()` builds it for claude.
  Any field that doesn't pass refuses the whole wake, so a refused flag never reaches argv.
  - This node's `claude`, then the prompt, always first. `--mcp-config` takes several values, and a
    prompt that starts with `-` gets a leading space so it can't read as a flag.
  - `--permission-mode`, one of auto, default, acceptEdits or plan; `--name "board @handle thread N"`.
  - `--allowedTools=a,b` as a single argument, so the option's variadic parsing can't take in or
    misread what follows. Each tool starts with a letter and has only `[A-Za-z0-9_*-]`
    (`mcp__message-board`, `mcp__github__*`): never a flag such as `--dangerously-skip-permissions`
    or `-p`, and never a rule like `Bash(…)`. The mode and tools are the node's own, from the
    allowlist file (`permission_mode`, `allowed_tools`), and core's values are ignored.
  - `--strict-mcp-config` (for `mcp = "board"`) and `--mcp-config <file>`.
  - `--session-id` (new) or `--resume` (resume), with a UUID; and `--model` only if it's a model
    name (letters, digits, `.` `_` `-` `:` `[]`, starting with a letter or digit).
- **The MCP config** is written owner-only, one per session (`<socket dir>/mcp/<handle>-<thread>.json`).
  - The board goes through this node's relay as the agent: `pointman-node mcp --socket <this node's
    socket>` with `MB_TOKEN`, `MB_SESSION` (the session id) and `MB_MACHINE`.
  - The agent's token comes from, in order: its token file
    (`~/.config/pointman/agents/<handle>.token`), its project's `message-board` server in
    `~/.claude.json`, or the user's. Either form is read (`board_of`): the remote /mcp's
    Authorization header, or `mb mcp`'s env. No token refuses the wake.
  - `mcp = "board"`: also the project's own servers (its `.mcp.json`, then its local-scope ones in
    `~/.claude.json`), and strict. `mcp = "all"`: only the board, which replaces the user's server
    of the same name.
- **The session's env:** `MB_RUN_ID`, and a PATH (herdr's panes start with a bare one): `~/.local/bin`,
  `/opt/homebrew/bin`, `/usr/local/bin` and the system's.
- **Runs** (core makes them before it sends the command):
  - Done (`PATCH /v1/node/runs/{id}`, `{"status": "done"}`) when the session goes idle after it was seen
    working, or after 30 s idle without being seen working (`wake.py`'s grace).
  - Failed with the reason when the command is refused, or when the session closes before it
    worked (after 5 s).
  - Failed with `limit` (`{client, resets_at, message}`, limits.rs) when a usage limit stopped its turn (its
    StopFailure): it goes idle as if done. A `claude -p` or Codex run that stops at its account's limit ends
    the same way, so core says the agent is out of usage until then (thread 11406).
  - An `agent.prompt` for a run that's going on gives it another turn, done when that one is.
  - `agent.stop` ends a run still on that session (done if it had worked, else failed).
  - Runs are kept on disk (`<socket dir>/wakes.json`), so a restarted node still finishes them.
  - Each command ends with `PATCH /v1/node/requests/{id}`, done or failed with why.
- **A wake for a session that's open** is refused ("already open: an open session gets
  agent.prompt"). Typing a whole wake prompt into it would arrive as a paste the model asks about.
  Core sends `agent.prompt` to an open session, and the next report corrects a core that thought it
  was closed.
- **Typed text** (`agent.prompt`, `session.prompt`) goes through the prompting rules above: no
  `!`, `/` or `#` first, no control characters, and only by herdr's `agent.prompt`.
- **A wake that meets a question at start** (the trust dialog, say) fails with the reason ("asked
  \"trust this folder\" at start, which the node doesn't answer: run claude in <folder> once
  yourself"), and its session is put away so it doesn't sit there blocking the next wake.
- **Sessions to core:** `POST /v1/node/agent/resident` with `{machine, sessions: [{handle, thread,
  state, session_id, since, state_since}]}`.
  - Sent whenever a session's state or id changes, and again after a reconnect; nothing is sent
    while nothing changes. Only while the node takes `agent.wake`.
  - `session_id` is Claude Code's own (herdr's Claude integration), else the one the wake gave.
  - `state_since` is when the session's state last changed, as the node saw it (an extra field;
    see "Found in core").
  - A 404 (a core without the endpoint) is said once in the log and carried on past.
- **Logs** give the command, handle, thread, pane, state, run and the reason for a refusal; never
  argv, env, a prompt or a token.
- A command meant for another machine (`machine` set and not this one) is refused.

### Terminals and agents' questions from the apps (MB-259): `terminal.open`, `session.answer`

Core's half and the whole interface are in docs/dev/terminals.md. The node's half (`terminals.rs`,
`questions.rs`) runs while it takes these kinds (`--with-terminals` on `packaging/install-macos.sh`, or
on `packaging/install-linux.sh`, which runs it as a systemd user service).

- **Off unless this machine says so.** `terminal.open` is refused unless `node-allow.toml` lists the
  kind: `terminals = ["session", "shell"]` (or one of them). Questions likewise need `questions =
  true`. `pointman allow --terminals session,shell --questions on` sets both, and `--terminals off
  --questions off` takes them away; the file's other settings stay either way. It's read for every
  open, question and answer.
- **The key.** `sealed_key` is a fresh 32-byte key sealed to this machine's vault key in a domain of
  its own (pointman-vault's `seal_terminal_key`): v1's layout (92 bytes), HKDF info `pointman terminal v1`,
  and `"{machine}\n{kind}"` as associated data. So no vault job opens or reseals it (shipwright's
  review, B1; vault jobs refuse secret ids below 1 too), and a key sealed for another machine's name
  or another kind doesn't open. A key that has opened a terminal here before is refused: their
  SHA-256s are kept (`<socket dir>/terminal-keys`, owner-only, the latest 10,000, rewritten whole and
  renamed into place). So a core that replays an old open and its frames can't type them into a new
  shell.
  - Known answer, for the apps: machine key 32 × `0x01`, ephemeral key 32 × `0x02`, nonce 12 × `0x03`,
    terminal key 32 × `0x09`, for a session on nixos, seals to
    `zo060cy2M+x7cMF4FKXHbs0CloUFDTRHRboFhw5YfVkDAwMDAwMDAwMDAwNmPdCnwW2bxM/t23gra9WkdyRO3OwH1FHEg6mtqlHvMoNpP35lyAIK+zuid/mqV8w=`.
- **Frames:** `{"t": "term", "id", "seq", "data"}`. `data` is base64 of ChaCha20-Poly1305 (no
  associated data) and its tag. The nonce is a big-endian u32 direction (0 app → node, 1 node →
  app) and the big-endian u64 seq. Each side counts from 0, one by one. An app's frame with any other
  seq, or one that doesn't open, closes the terminal. An empty one says the app's still there. At
  most 32 KiB in a frame out, 64 KiB in.
  - Known answer, for the apps: under a key of 32 bytes of 9, the app's frame 5 holding `ls -la\r` is
    `IyoYiro8KQvvsor3Pz6BdOFsIi7uBGo=`.
- **Control** (`term_ctl`): `resize {cols, rows}`, `keys {on}` and `close {reason}` come in;
  `opened {cols, rows}` and `closed {reason}` go out.
- **A shell:** a PTY (`/dev/ptmx` and its slave, both opened close-on-exec) with the person's login
  shell (their account's, from `getpwuid_r`, else `$SHELL`) as a login shell, in its own session, in
  `folder` (home when there's none; it must exist). Its environment is its own: HOME, USER and
  LOGNAME (the account's), SHELL, a PATH with `~/.local/bin` and Homebrew's, TERM (`xterm-256color`),
  LANG and TMPDIR. None of the node's. Keys go in from the start when core says `keys` (it does for a
  shell). A resize sets the PTY's size, so the shell hears SIGWINCH. Input the shell isn't reading
  closes it rather than drop half a paste. Closing hangs up its whole session, every job it started
  included (each process's `getsid`, since a Mac's `pkill` can't): SIGHUP, then SIGKILL after 2 s.
- **A session:** an agent's resident pane, found by handle and thread. With no thread, it's the
  agent's newest session here. herdr 0.9 has no raw output, so the node reads the pane's screen with
  its colours every 120 ms. It sends the whole screen first (cursor hidden: the agent draws its own),
  then only the rows that changed. `opened` carries the pane's own size. It's read-only: what the app
  types is dropped until `keys {on}`, then goes in as the keyboard sent it (`pane.send_text`, control
  keys and escapes included; a character split across frames waits for its other half). Typing into
  a session is as much as a shell (Claude Code runs `!command`), so before each keystroke the node
  checks the agent's still there: once it's gone, the pane is a shell, and the terminal closes.
- **Its job lasts as long as the terminal.** Core takes `terminal.open`'s end as the terminal
  closing, so the node reports it done only when it closes ("shell on <folder> closed after N s:
  <reason>", with bytes each way), or failed with why it couldn't open. Cancelling the job closes it.
- **Closing:** after 15 minutes without an app frame that opens (`closed {reason: "idle"}`; output,
  and anything core makes up, don't count, so apps send an empty frame every 5 minutes while it's on
  screen), after 8 hours whatever happens, when the stream drops (core never sends the open again, so
  nothing would carry its frames), on `close` from the app or core, or when its shell or session
  ends. At most 8 are open, ids reserved before anything's awaited, so neither a ninth nor a second
  open of one id slips in.
  While over 4 MiB waits to go to core, output is held back, so a shell printing fast slows down
  instead of filling memory.
- **Questions:** while the node takes `session.answer` and its allowlist says `questions = true`, it
  looks at its resident sessions every 700 ms. One that herdr says is `blocked` has its screen read for a Claude Code dialog: the menu
  (the chosen option marked `❯`, the rest lined up under it, numbered or not, wrapped lines
  joined) and the text above it, up to a rule (at most 20 lines). Once it reads the same twice it's
  sent: `POST /v1/node/questions` `{handle, thread, pane, kind, text, options: [{key, label}]}`.
  `kind` is `permission` for "Do you want to…", else `question`, and keys are the options' places
  ("1", "2", …).
  - A screen without a menu, or the trust question at start (the waker's), isn't sent. Options that
    stop it asking again ("don't ask again", "allow all") are left off the card and never answered.
  - "The same question" is the whole dialog (from its rule, every option in full), by its hash, not
    the card's shortened text.
  - When the pane stops asking, or asks something else, the node sends `PATCH
    /v1/node/questions/{id}` `{state: "gone"}` (not for one it answered). A refused send is tried
    again after 5 minutes, and a failed one after 30 s.
- **`session.answer`** `{question, handle, thread, pane, key}` is typed only while the allowlist says
  `questions = true`, for a question this node sent and still has open, for that pane, with a key
  among its card's options, while the pane is still blocked on the same question. The question is
  taken before anything's awaited, so of two answers at once only one is typed. It moves the choice with arrow keys from the one chosen on screen,
  then presses Enter. Otherwise it fails with why, nothing is typed, and core opens the card again.
- **Logs** say which terminal, its kind, target, size and bytes each way, and which question and
  option. Never what's typed or shown, a question's words, or a key.

- **Programs' status (OSC 7501, `osc7501.rs`).** A shell's output is read for `ESC ] 7501 ; … ST` as it
  comes: records kept by the spec (replace, clear beneath, limits, base64 text without control
  characters, 256 at most), blocked, error and done ones raised as records `terminals/<term>/root` and
  `terminals/<term>/id/<id>`, working and blocked dropped at a new prompt (OSC 133 A) or the shell's exit,
  all at a reset (RIS) or when the terminal closes. `OSC 7501 ; ?` is answered into the shell.

### Signed by the person's device (MB-269, step S3; docs/dev/terminals-signing.md)

Core can't make a node open a shell, type into a session or press an answer: those need a signature from
a device the person pinned **at this machine**.

- **Pinning:** `pointman init` pins your network's first device (the one that's in without being let in and
  is pinned on every machine; init asks while that isn't settled), after you compare its fingerprint with
  Settings › This device on it. It asks core for the workspace
  owners' devices (`GET /v1/node/devices`, with the node's token), works out each listed key's fingerprint
  itself, and pins the one that matches, with the workspace it signs for: `devices = [{name, key,
  fingerprint, handle, added}]` and `workspace` in node-allow.toml. Core can list a key of its own, but
  the person would have to check its fingerprint here. Every other device is trusted through its chain of
  joins back to it (terminals-signing.md, "One check per device"). `pointman devices` lists core's devices,
  each In or Waiting, flags a pinned key core no longer has, and says what needs signing. `pointman devices
  remove <fingerprint>` unpins one. `sudo pointman devices add <device>` lets a waiting device in, signed
  with the machine's own key (`sudo pointman machine key`).
- **What needs a signature:** `require_signed` in node-allow.toml (`shell`, `session`, `keys`, `answer`;
  `allow --require-signed …`, or `default`). Unset, it's `shell`, `keys` and `answer` once a device is
  pinned, and nothing before (James, thread 2800 [3955]: everything now, signing straight after).
- **The check,** for `terminal.open` and `session.answer` carrying `signed: {device, payload, signature}`:
  the device is pinned here; ECDSA P-256 with SHA-256 over `"pointman-sig-v1\n" + payload` verifies
  (raw r‖s, either half of S); the payload's `op`, `machine` (this one) and `ws` (the pinned workspace)
  are right; `ts` is within 60 s; its `nonce` (32 hex) hasn't been seen in 10 minutes. Then the rest
  must match the job exactly: for an open, `kind`, `handle`, `thread`, `folder`, `open_id` and
  `sealed_key_sha256` (SHA-256 of the 92 decoded bytes, lowercase hex); for an answer, `question`,
  `pane` and `key`. A refusal says why and names the device, never what was signed.
- **A signed terminal's frames carry a tag:** `0x00` and keystrokes, or `0x01` and a control as JSON
  (`{"op": "keys", "on": true}`, `resize`, `close`). An empty frame is still the app being there. Core's
  plaintext `keys` is ignored for it, and anywhere `keys` needs a signature. An unsigned terminal's
  frames stay raw keystrokes.

### `pointman-node mcp`: one Claude Code session's MCP server

```sh
claude mcp add --scope user message-board -- /path/to/pointman-node mcp
```

A stdio MCP server that relays each JSON-RPC line from stdin to the node's socket and writes each
answer to stdout. Headers: `authorization: Bearer $MB_TOKEN`, `x-mb-session: $MB_SESSION` and
`x-mb-machine: $MB_MACHINE` when those are set; `accept` and `content-type` always; and after
`initialize`, the version core and the session agreed on as `mcp-protocol-version`. Without
`MB_TOKEN` the node refuses its calls (401, a JSON-RPC error): a session never acts as the node.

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

### `pointman-node update --kinds a,b [--socket PATH]`

Tells the running node, through its socket, what it takes from now on, in place of `run --kinds` (`--kinds ""`
for none of its own, `all` for every kind this build takes). Its extensions' kinds and `--reports`' health
checks stay: an update on mac-m4 had dropped rota's, github's and `pane.open` (thread 6653 [7869]).

### `pointman devices [list | add <device> | remove <fp>]`

A person's devices and machines, each In or Waiting; `sudo … add` lets one in with the machine's key, and
`remove` unpins one pinned here (above; James, thread 4551 [5364]; thread 8284).

### `pointman allow [--folder <path>] [--terminals session,shell|off] [--questions on|off] [--require-signed …] [--allow-file PATH]`

Adds a root to this node's allowlist (above) and prints the folders now allowed; sets which
terminals the apps may open here and whether agents' questions go to them, and what needs a pinned
device's signature. The file's other settings stay. It's this binary's
`allow` (also `node allow`); where `pointman` is still the Python CLI, `pointman allow` runs this
one, so people never type `pointman-node` (James, thread 4555 [4708]).

### `pointman hook <Event> [--socket PATH]`, `pointman hook install | remove | status`

What Claude Code runs on each hook event (see "Claude Code's hooks" above): always exits 0, within a second,
with nothing on stdout. `POINTMAN_HOOK_DEBUG=1` says on stderr why the node didn't hear it. `install`,
`remove` and `status` are for a person's own sessions, in `~/.claude/settings.json`.

### `pointman-node session-exec <file>` (hidden)

Run by the node in a resident session's pane, as above; not for people.

### `pointman-node bench [--socket PATH] [--n 50] [--method tools/list] [--startup]`

Sends N requests through the socket one after another (after one not counted), with `MB_TOKEN`
from the environment (the node refuses calls without one), and prints min,
median, p90, max and mean. With `--startup`, launches `pointman-node mcp` N times instead and times each
from launch to its answer to `initialize`.

## Testing

- `cargo test`: 98 unit tests, 6 for the command line, 17 end-to-end tests and 9 for terminals. The
  live session tests are ignored by default (they start a herdr server; see below).
  - Unit: frames, header filtering, reply matching out of order, calls failing with a dropped stream
    or waiting for one, frame limit, backoff, offer changes, config precedence, socket permissions,
    relay answers and the relay's cache, report bodies, the key file. For sessions: handles, labels
    and agent names, herdr's states mapped, process ages, quoting, the start-up question, launch
    checks, refusing herdr's default session, `session-exec` reading and removing its file, and ops
    on the socket while herdr isn't running (which mustn't start it). For core's wakes: every field
    checked (refused permission modes, tool rules, models that look like flags, non-UUID ids), argv
    exactly, a prompt starting with `-`, the allowlist (missing, inside, outside, a link out of a
    root, `..`, a root's name as a prefix, `pointman allow`), the board token's order (token file,
    project, user) and both forms of entry, the MCP config for board and all (owner-only), how runs
    end, the session's PATH, and typed text without escapes.
  - The command line (`tests/cli.rs`): the real binary against a stand-in core (a plain HTTP server
    that records each request): `post` to a channel and a DM, with stdin's text and `--reply-to`;
    core's refusal said as core said it; `vault run` with variables (the command's exit code passed
    on, no value in its output) and with a whole file (0600 in a 0700 folder, removed afterwards);
    with no machine key, no ticket is spent and no key is made. Unit tests: agent.toml's keys, the
    paths' list, health's fix items, error messages.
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
  - Terminals and questions (`tests/terminals.rs`): the real binary, a mock core, and for sessions a
    stand-in herdr on a socket of its own (`XDG_CONFIG_HOME` in a scratch folder, so never a herdr
    anyone uses). Shells are `/bin/sh` (`--shell`) in a scratch folder.
    - A shell: keys in and output back, its folder and its clean environment, a frame again, one
      under another key and one from a stale seq all dropped, a resize the shell sees, a close from
      the app, the shell's own exit (its code in the reason), and nothing typed or shown in the log.
    - Refused: a kind the allowlist doesn't list (the app hears why), a key used before, a key
      sealed to another machine, a session with no agent there.
    - Closed when idle (`--terminal-idle-secs`), when the job's cancelled, and when the stream drops.
    - A question read off a blocked pane and sent once, answers that aren't options or for another
      question refused, a tap typed as arrows and Enter, no answer twice, no `gone` for an answered
      one, and `gone` for one answered in herdr instead.
    - A session watched: the pane's size, the whole screen then only a changed row, keys dropped
      until `keys on`, then typed as they came, and closed when the session ends.
    - Signed (MB-269): unsigned, an unpinned device, another key's signature, a stale time, another
      machine, kind, sealed key or open id, and a replayed nonce all refused; a signed shell taking
      tagged keys and sealed `keys`, `resize` and `close`, ignoring core's plaintext `keys`, and closing
      on an untagged frame; answers unsigned or signed for another option refused, the right one typed.
    - `devices` (`tests/cli.rs`, cli/devices.rs): In or Waiting; init pins by the fingerprint worked out
      from the key, never core's; `sudo … add` signs the join the apps sign, and without root says so.
  - Video panes (`tests/video.rs`, docs/dev/video.md): the real binary, a mock core, a stand-in Python
    extension whose `video` pane sends made-up JPEGs while it's watched, and the app's side (a key sealed
    as a terminal's of kind `video`, the open signed by a pinned device).
    - Frames come sealed on `/video` with their seq rising (the nonce's seq is the one inside), none through
      core; the extension hears `pane.viewers` and hints as `pane.input`; two paths get the same frames;
      `direct` on and off; `closed` with `bytes_down`, which is what arrived.
    - Refused, never reaching the extension: unsigned, no key, another device, signed for another target,
      extension, open id, key or op, a terminal's key, a key used before, a replayed nonce; attaches under
      another key, a `term_attach` on `/video`, or for a pane not open here, closed without a word.
    - A slow reader gets the newest frame, not a queue; a pane nobody watches closes after
      `--video-no-viewer-secs` (`no_viewer`); frames over 4 MiB dropped and said once; a watched pane is
      `direct` again after a drop; over iroh (ALPN `pointman/video/1`) frames come length-prefixed and a
      ping gets an empty one.
    - Sound: `opened` says the pane's audio; sound comes on the same path with direction 2, its own seq
      from 0, in order and nothing skipped; turned off, none comes and the extension hears no path wants
      it; on again, later seqs in order; `bytes_down` counts it.
    - The real cam extension (`#[ignore]`; `CAM_BIN` and `CAM_MANIFEST`), its test card: JPEGs of the size
      `opened` says on the listener and over iroh, ADTS sound that stops when both paths turn it off, and no
      ffmpeg left under cam once the pane closes.

  Every test relay gets its own `MB_CACHE`, so tests never touch the cache `mb mcp` uses.
- `scripts/e2e_local_core.py`: against a **real local core** (`scripts/local_core.py`: a fresh data
  dir, `MB_STREAM=1`, throwaway tokens made like `tests/test_server.py`'s `make_token`, and every
  `MB_*` setting cleared so nothing reaches a real service). It checks that the node is listed in
  `/api/nodes`, that a person's `node_ping` is done, that cancelling a running one stops it, that
  `update` changes `/api/nodes` without reconnecting, that `initialize`, `tools/list` and
  `tools/call whoami` work through `pointman-node mcp`, that the node reconnects after core restarts, and
  that no token is in its log. Then it measures. It never uses the production core or a real token.

- `scripts/e2e_secrets.py`: the vault's jobs against a **real local core**, set up as
  `tests/test_secrets.py`'s `board` fixture is: @james's thread mentioning @scene and @editor, their
  sessions registered as runs, and two machines, each a Rust node with its own token, key file and
  home.
  - **studio:** its key reaches core and is approved by the fingerprint it logs. @scene shares
    OPENAI_API_KEY from `~/a/.env` with `share_secret`, through `pointman-node mcp`; @editor saves it into
    `~/b` with `save_secret`. The file matches and is owner-only, and Python's vault opens the seal
    the Rust node made, from the same key file.
  - **Claims:** while studio takes the secret kinds, a Python-style `POST /api/requests/claim` for
    studio returns none of them. Without them, it returns the queued one.
  - **laptop, approved late:** @editor's save there fails, then once laptop is approved, core has
    studio reseal for laptop, and laptop saves into its own home.
  - Finally it looks for the value, and for either machine's private key, in every tool answer,
    post, request, both nodes' logs, the relays' logs, core's log and core's database.
- `scripts/e2e_files.py`: uploads and publishing (`src/files.rs`) against a **real local core**,
  twice: core keeping files itself, then with a bucket (`local_core.py --s3`, moto), so parts go to
  presigned URLs. Each time files.rs's ignored test publishes a 50 MB file and a small one as one
  asset over a real stream, then uploads the big one again. The script reads the asset back as a
  person, downloads both files and checks their bytes, and checks the second upload sent nothing.
- `tests/sessions_live.rs`, against a **live herdr**, only ever in the node's own test session
  `pointman-node-test`. Each test stops that session's server first, so the node starts it, and stops it
  at the end, also when a test fails. Panes run `/bin/sh` with a config of the test's own.
  - **With a stand-in for claude** (`tests/fixtures/standin_claude.rs`, compiled by the test into a
    file named `claude`, since herdr prompts only a process it recognises). It turns bracketed paste
    on, can show Claude Code's trust dialog word for word (`--ask`, or a `.standin-ask` file), reports
    its state to herdr as an integration would, and says only how long each prompt was.
    - Asking doesn't start herdr.
    - The trust dialog leaves `session.start` `blocked` with the question named, and nothing is
      pressed.
    - `session.start` starts herdr headless and passes the folder and env; workspace, tab and pane
      are labelled.
    - Starting again answers `existing`. A second thread gets a tab in the same workspace, a second
      agent its own workspace.
    - A two-line `session.prompt` goes in as one message, through herdr's `agent.prompt`.
    - Refused, with nothing typed: `/exit`, `!rm -rf ~` and `#remember`, and a prompt to a pane
      herdr doesn't take for an agent (`/bin/sleep`).
    - A restarted node finds all three sessions in their panes, with `since`.
    - `session.stop` closes one, and the others stay. A program that ended is `exited`, refuses
      prompts, and starts again in its own pane.
    - Stopping the last tabs removes the workspaces. No argv, env or prompt text is in the node's
      log, and no launch file is left.
  - **Core waking agents** (`core_wakes_resident_agents_through_the_node`): commands from the mock
    core, the stand-in as `--claude-bin`, the board tokens and allowlist in the test's own files.
    - With no allowlist, a wake is refused and its run failed with the reason. `pointman allow` then
      adds the root.
    - Refused, each with its reason and its run failed: a folder outside the root, a link out of
      it, a client outside the allowlist, `bypassPermissions`, `Bash(rm -rf /)`, a session id that isn't a UUID, a
      model `--dangerously-skip-permissions`, and a command for another machine. Nothing starts.
    - An allowed wake: argv exactly as built, with the prompt first, the run id and PATH in the
      env, and the owner-only MCP config. That config holds the board through the relay with the
      token file's token (over the project's), plus `.mcp.json`'s and the project's servers.
    - The request is done, then the run done when the session is idle after working. The session's
      state and id go to core (404 there: said once in the log).
    - `agent.prompt` is typed into the open session and its run is done. A wake for the open
      session is refused, and so is a prompt for one that isn't there; both runs fail.
    - `agent.stop`, and core hears it's gone. A resume wake carries `--resume` with the same id.
    - A session that closes before it works fails its run.
    - No prompt, token or argv in the node's log.
  - **One real `claude`, supervised** (needs `MB_NODE_REAL_CLAUDE=1`): a fresh temporary folder,
    `--strict-mcp-config` with a config that has no servers (no board, no token), first prompt
    "reply with the word ok", then `session.prompt` "now reply with the word two", then
    `session.stop`.

```sh
cargo test --test sessions_live -- --ignored --nocapture --test-threads 1                 # the stand-in
MB_NODE_REAL_CLAUDE=1 cargo test --test sessions_live real_claude -- --ignored --nocapture   # one real claude
```
- `uv run python crates/pointman-vault/scripts/compat.py` (from the repo root): Rust and Python open each
  other's seals in both formats, from the same key file, with the same fingerprint.

```sh
cd node && cargo build --release
PYTHONDONTWRITEBYTECODE=1 ../.venv/bin/python scripts/e2e_local_core.py --n 200 --launches 20
PYTHONDONTWRITEBYTECODE=1 ../.venv/bin/python scripts/e2e_secrets.py
PYTHONDONTWRITEBYTECODE=1 ../.venv/bin/python scripts/e2e_files.py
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
| Binary size (stripped, thin LTO, unwinding) | 5,770,032 bytes (5.5 MiB) with core's wakes; 5,587,088 with the vault and herdr's client; 5,088,528 before resident sessions; 2,657,120 before the vault |
| Node memory (RSS), connected, before any call | 7.3 MB; 7.8 MB with the vault |
| Node memory (RSS), idle, after about 430 calls, a cancel and a reconnect | 7.8 / 7.9 MB; 8.4 MB with the vault |
| `pointman-node mcp` memory (RSS), idle | 6.7 MB; 7.1 MB with the vault (a Python relay on `mb mcp`'s `LocalMCP`: 40.2 MB) |
| Node connect: TCP, WebSocket upgrade, hello, welcome (node's log, `ws://` locally) | 2–5 ms |
| `pointman-node mcp` start-up, launch to `initialize` answered by core | median 4.56 / 4.37 ms, p90 5.58 / 4.85 (n=20; one cold first launch took 41 ms); 4.46 / 5.00 with the vault |
| Same for a Python relay on `mb mcp`'s `LocalMCP` (no CLI import, no session lookup, so `mb mcp` itself is slower) | median 73.9 / 71.9 ms, p90 76.0 / 73.5 (n=10); the PRD measured 84 ms for `mb mcp` |
| `tools/list` through the socket and stream (`pointman-node bench`) | median 1.30 / 1.41 ms, p90 1.50 / 1.64 (n=200) |
| `ping` through the socket and stream | median 0.55 / 0.59 ms, p90 0.61 / 0.68 (n=200) |
| `tools/list` over HTTP as `mb mcp` sends it, keep-alive | median 1.00 / 1.01 ms, p90 1.11 / 1.25 (n=200) |
| `tools/list` over HTTP, a new connection each (no TLS) | median 9.43 / 9.08 ms, p90 10.05 / 9.73 (n=200) |
| `node_ping`: a person queues it, polled until done | 89 ms (polling at 50 ms steps; first run) |
| Cancel to stopped (core notices, sends `cancel`, node stops it) | 128 / 70 ms |
| Back on the stream after core restarts | 0.96 / 0.93 s after core was started again (core's own start-up included) |
| Resident session (stand-in), `session.start` to answered, herdr started too / herdr already up | 0.59–0.71 s / 0.06–0.18 s; idle 0.1–0.4 s after |
| Resident session (stand-in), `session.stop` | 0.13–0.14 s |
| Real `claude` 2.1.284 (Opus, "reply with the word ok"), from herdr's log: start to herdr recognising it / to idle | 0.6 s / about 4.2 s (herdr's own start included; 3.8 s from typing the command in run 1) |
| Real `claude`: `session.prompt` "now reply with the word two" to idle; `session.stop` | about 2.8 s (1.4 s in run 1); 1.4 s (Ctrl-C twice, then the tab) |
| Core waking a resident agent (stand-in): `agent.wake` to the request done / to the run done | 0.10–0.64 s (herdr started too) / 0.76–1.38 s |
| Vault jobs in the node, from the command to its report (studio's log, `scripts/e2e_secrets.py`) | share 6 ms, reseal 6 ms, save 13–25 ms (most of it `git check-ignore`) |

Over loopback the stream adds about 0.3–0.4 ms to a call compared with plain HTTP on a kept-alive
connection: the extra hop through the socket, and core running the call through its in-process
client. That's what it costs in return for one connection that's always open.

## Decisions, and readings of stream.md

- **`machine`** is the config's `name` (else this computer's name), not the hostname, because
  that's the name the Python node gives its machine (`claim(machine=cfg.name)`, sessions, usage), so
  requests meant for a machine reach the Rust node on it. `--name` names the node; `--machine`
  overrides. So `pointman-node run --name studio-rs` on James's Mac is node `studio-rs` on machine `studio`.
- **Ping interval** comes from `welcome.ping` (20 when absent); dead after three intervals of silence.
- **Bodies** pass through the node untouched (`RawValue`), never parsed or re-encoded.
- **The socket only carries `/mcp`**, as stream.md says. Other paths are for the node itself.
- **`pointman-node mcp` asks core first**, for `initialize` and `tools/list` too, so the session gets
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
- **Update** is triggered through the socket (`pointman-node update`), not SIGHUP: one way, scriptable,
  and it answers whether core heard at once.
- **The machine key** is sent once per run (and once more if `update` first adds a secret kind),
  retried until core answers; a 4xx stops it. A key file that can't be read stops `run` at start,
  when it takes a secret kind.

## Found in core

- **A stream-only machine was never "online" for resealing** (`vault.online()` only knew the Python
  node's heartbeat). Fixed in core (7f977ce): a stream node on that machine taking `secret_reseal`
  counts. `scripts/e2e_secrets.py` still stands in for the heartbeat if it ever has to, and says so;
  since the fix it doesn't.

- **Idle sessions might never be put away** (`waking.py`, being written). `put_away` measures idle
  from `resident_sessions.updated_at`, and `report()` deletes and rewrites every row of a machine on
  each report. So any one session's change resets every session's clock, and on a machine where one
  agent is busy, the idle ones stay open. Suggested: keep `updated_at` for rows whose state didn't
  change, or use the `state_since` the node now sends (when the state last changed, as the node saw
  it).

## Found with herdr and Claude Code (for resident sessions)

- **No question at start** in a fresh temporary folder, with James's Claude Code settings (2.1.284,
  auto mode): the session went straight to the first turn.
  - Claude Code's binary has the trust dialog's exact words, and it focuses "No, exit" first, so the
    earlier "Enter takes Yes" rule would have exited Claude.
  - The node now answers no question, and reports a session at one as `blocked`.
  - The development-channels confirmation isn't answered either; sessions.md no longer loads channels.
- **herdr prompts only a process it recognises by name**: `agent.prompt` refuses an agent only a
  hook reported ("not an active named agent", or "no longer the pane foreground process" when it's
  reported as `claude` over another program). A native binary named `claude` is taken. Hence the
  stand-in in Rust.
- **herdr didn't report `working` for the first turn**: `unknown` until it was idle. Hence
  unknown → working.
- **After Claude Code exits, herdr still says `idle`**: exited comes from the pane's processes.
- **`--mcp-config` takes several values** and swallowed a prompt placed after it as a file name.
  The prompt has to come first (`claude "<prompt>" --mcp-config …`), as sessions.md has it.
- **Claude Code runs in vim mode here** (`-- INSERT --`). The node never sends Esc; `agent.prompt`
  and Ctrl-C behave.
- **`SocketTarget::session("default")` is herdr's default session**, so the node refuses that name.
- **PATH:** a herdr server the node starts gives its panes the node's PATH. Under launchd
  (`packaging/install-macos.sh` sets no PATH) that's `/usr/bin:/bin:/usr/sbin:/sbin`, where `claude`
  (in `/opt/homebrew/bin`) isn't found. The waker should send `argv[0]` as an absolute path, or PATH
  in `env`; or the plist should set PATH.

## Not done yet

- Porting the rest of the Python node: heartbeat, sessions, usage, lookups, waking, media jobs and
  extensions. Each moves onto the stream as calls to the endpoints it already uses, one kind at a
  time. All three vault request kinds are done. `use_secret` isn't a node job: `mb vault run` redeems
  its ticket from the CLI, which is still Python.
- `pointman-node mcp`: no session lookup from Claude Code's process (see above).
- Resident sessions: `resume_argv` for herdr 0.9.3's own resume after a herdr restart (installed:
  0.9.0); answering questions the node doesn't know yet.
- Core's wakes support Claude Code and Codex CLI. Codex uses `codex exec --json` through the run
  keeper, even when core marks it resident. Posts received while it runs are queued for another
  turn in the same Codex conversation; its thread ID is kept against core's session ID. Each agent
  has a private Codex home under the node's state folder, with its Pointman MCP identity and the
  machine's subscription login. The board tools are approved automatically; shell commands keep
  the workspace sandbox and cannot ask for approval. `plan` uses a read-only sandbox. `pm add codex`
  installs it where it isn't. Gemini agents aren't supported yet (`pm add gemini` installs it). There's no
  per-agent idle limit here: core decides, with `agent.stop`. A cancel for an `agent.wake` already
  starting doesn't undo the start. The development-channels confirmation, if channels come back, needs its text
  found and a rule added.
- Not yet run against a deployed core over `wss://`. The TLS path was checked against a local TLS
  listener with a self-signed certificate, which rustls rejected as it should.
- Packaging: launchd/systemd units, signing, auto-update.
