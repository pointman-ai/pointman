# Agents drive shells

**Status:** core's part built (MB-388, branch `panels/core`); the node (MB-389, ttydirect) and the apps
(MB-390, ttyapp) build to this page · **Epic:** MB-386 Panel Control (owner panels) · **Thread:** #pm-agents
"Panel Control" (7347)

James, 7347 [7360]: agents type into my shells. [7373]: and I can start something myself, then ask an
agent to take over, or just to read it and give feedback. 1018 [7321]: no checks beyond joining the
network.

So an agent can:

- **open a shell on its person's screen** and type in it while they watch: to walk them through
  something, one step at a time;
- **read, or type in, a shell the person opened**, once they let it (one tap), until they take it back.

## How it goes

1. **An agent opens one.** `open_pane(shell={"folder": "~/x"}, machine="studio")` puts a pane in the
   person's layout:
   `{"kind": "terminal", "terminal": {"kind": "shell", "machine", "folder", "driver": "<agent>"}, "ref": "<random>", "opened_by": "<agent>"}`.
   With `"command": "nvim ."` (EXT-16) the pane's `terminal` has it too, and the shell starts that program
   instead of a prompt: one line, at most 1024 characters, no control characters. The layout refuses one
   anywhere but on a shell.
2. **Their app opens it at once:** no card and no tap. It's a normal shell open
   (`POST /v1/workspaces/{ws}/terminals`, [terminals.md](terminals.md)), signed by the device, plus:
   - `driver` (the agent's handle), `driver_until` (unix seconds, integer: now + 1 h by default, at most 8 h
     ahead) and `driver_mode` (`type`). With a signature, all three are in its payload too, and core checks
     them like the rest;
   - `pane_ref`: the pane's `ref`. It's for routing only and isn't signed.
   - `command`, when the pane has one, in the body and in the signed payload. Core and the node refuse one
     that isn't exactly what the device signed, and one in an unsigned open
     ([terminals-signing.md](terminals-signing.md), "A shell that starts a program").
3. **Core** sends the node `terminal.open` with `driver`, `driver_until` and `driver_mode` in its params,
   and keeps them, with `pane_ref`, on the terminal's record.
4. **The agent drives it** with `send_terminal`, `read_terminal` and `wait_terminal` on the pane's address.
   Each one is a `terminal.drive` job to the node that holds the terminal, and the tool answers with what
   the node says.
5. **The person watches** every key in their pane. A banner says "@x is typing · Take back" (or "@x is
   reading"). Take back sends a sealed control, and the node stops taking the agent's jobs.

**A shell the person opened.** Every shell pane in the layout carries a `ref` (the app adds one), sent as
`pane_ref`. **Let @x read** or **Let @x type** in the pane's menu sends a sealed control (below). The
agent sees it in `read_pane_layout` ("shell on studio in ~/x · @x may type in it") and drives it the same way.

## Who decides: the node

The node is the only authority on who may drive a terminal. It takes a driver from:

- **the signed open** (`driver`, `driver_until`, `driver_mode` in the device's signed payload), or
- **a sealed control** in a signed terminal's `term` frame (tag byte `0x01`, then the JSON):
  - `{"op": "driver", "handle": "panels", "until": 1760100000, "mode": "read" | "type"}` sets it;
  - `{"op": "driver", "handle": null}` takes it back.

Core can't forge either. An unsigned terminal never gets a driver.

**The node says what it decided.** Whenever the driver is set, renewed, expired or taken back, the node
sends `term_ctl {"op": "driver", "id", "handle", "until", "mode"}` (all null when there's none). Core
passes it to the opener's apps (the banner follows it) and keeps it on the terminal's record. Core only
routes and refuses early by that record; the node checks again.

- `read` and `wait` need either mode, and `send` needs `type`.
- The node renews `until` to an hour ahead on each use, never past the terminal's own 8 hours, and says so.
- The driver goes when the terminal closes.

## `terminal.drive`

A core kind (`terminal.`), so only core makes it, and only the node bound to the terminal's machine and
workspace gets it, as with `terminal.open`. `create_job` refuses it, and `get_job` doesn't show it.

```json
{"terminal": "term_7", "handle": "panels", "op": "send", "text": "ls -la", "keys": ["Enter"]}
{"terminal": "term_7", "handle": "panels", "op": "read", "lines": 40}
{"terminal": "term_7", "handle": "panels", "op": "wait", "pattern": "\\$ $", "timeout": 30}
```

- **send:** the text as it is, then each key in order, using tmux's key names (`Enter`, `Tab`, `Escape`,
  `Up`, `C-c`…). At most 4096 characters and 64 keys.
- **read:** the last `lines` lines (1–1000) of the screen and its scrollback, as plain text.
- **wait:** until the regex matches over the last lines (Rust's regex: `^` and `$` at each line's ends, no lookarounds or backreferences, which core refuses), for at most `timeout` seconds (≤50). The node checks it on each chunk of output.
- **The result** (`PATCH /api/requests/{id}`, `done`): `{"text": "<last lines>"}`. `wait` adds
  `"matched": true|false`. For `send`, it's the screen about 300 ms after the last key.
- **Refused** (`failed`): a one-line `message` the agent sees as it is ("James took back the keys").
- Core cancels a job it stopped waiting for (its wait + 5 s).

The node reads with a screen model of its PTY (the `vt100` crate, 1000 lines of scrollback).

## The tools (MCP)

| Tool | Does |
|---|---|
| `open_pane(shell={"machine", "folder", "command"?}, at?, split?, new_tab?)` | Puts a shell on the person's screen with the agent let type in it, running `command` (`nvim .`) when it's given. Answers its address |
| `send_terminal(address, text?, keys?)` | Types, then answers with the screen |
| `read_terminal(address, lines=40)` | The last lines |
| `wait_terminal(address, pattern, timeout="30s")` | Waits for a regex, then answers with the screen (or "not seen") |
| `read_pane_layout()` | For each shell: where it is, what it runs, and who may read or type in it |

**A prompt a person types in shows what they type.** Never open one that hides it (`read -s`, `stty -echo`): the
terminal then looks as if it takes no keys. For a value that has to stay hidden, use `ask_secret`'s form.

A shell just put on the screen takes the app a moment to open, so the terminal tools wait up to 8 s for it.

**Fast, in one process.** A drive skips the change feed's burst window both ways: the tool wakes the nodes'
claim in-process (`streams.kick_jobs`), and the node's report wakes the tool in-process
(`terminals.drive_waits`). That assumes one core process, as the terminal relay does already. With more
than one worker, a drive whose node or report is on another worker isn't lost or stuck: it falls back to
the change feed (Postgres NOTIFY reaches every process), about 20 ms slower each way. Loopback, release
node: `read_terminal` 10 ms, `send_terminal` 65 ms (50 of them the node waiting for output to settle).

## What this changes about terminals

Terminals stay end to end everywhere else: core never sees a frame. **While an agent drives a shell**,
what the agent types and reads goes through core in plaintext, because the agent's tools are core's. Core
doesn't keep it or log it. It audits each drive as `terminal.driven`: the agent, the machine, the op and
how many bytes it typed, never what. A core that lied could act as the agent, but only on a terminal the
person let that agent drive, and only until `until`.

## Where it is

| | |
|---|---|
| `server/pane_agents.py` | `open_pane` gives an agent's shell pane its `driver` and `ref`; `pane_at` |
| `server/terminals.py` | `driver*`, `pane_ref` and `command` on the open, `driven` (a pane's terminal), `drive` (the job, its checks, the audit), the relay's `driver` op |
| `server/v1/terminals.py` | `POST …/terminals` takes `driver`, `driver_until`, `driver_mode`, `pane_ref` |
| `typed/panes.py`, `typed/terminals.py` | `open_pane(shell=)`, `send_terminal`, `read_terminal`, `wait_terminal`, `read_pane_layout`'s shells (TYPES-14: AgentPaneService and TerminalService's agents' calls) |
| `server/pg.py` | `terminals.driver`, `driver_until`, `driver_mode`, `pane_ref`, `command` |
| `tests/test_agent_terminals.py` | Opening one, each op end to end, the node's word on who may drive, the refusals |

## The behaviour: how to walk someone through it

[pointman-walkthrough](https://github.com/pointman-ai/pointman-walkthrough) is a behaviour ([behaviors.md](behaviors.md))
every workspace's catalogue has. Its SKILL.md
covers how to show someone something one step at a time, take over a shell, or only review one, and
what never to type there. A node with it installed and allowed adds it after the wake prompt of every
run there (thread 6914 [9835]). The tools' own descriptions carry the basics for every agent.
