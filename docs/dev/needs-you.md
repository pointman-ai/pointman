# Needs you: records, and OSC 7501

James, thread 7940 ([7939], [9134]): Needs you becomes a list of **records**, each reported by whoever
knows, on the model of OSC 7501, Mitchell Hashimoto's program status protocol
([spec](https://www.superlogical.com/rex/docs/build/program-status)). A program says, robustly, that it's
blocked, done or failed, and Needs you shows it with a button that does something about it. This is MB-413
(records) and MB-415 (hooks and OSC 7501) of epic MB-410; the plan is boardsmith's
(pointman://asset/1559).

## A record

```json
{
  "id": "mac-m4/terminals/term_42/build",
  "state": "blocked",
  "kind": "permission",
  "app": "terraform",
  "title": "terraform apply",
  "msg": "Apply 3 to add, 1 to change, 0 to destroy?",
  "for": ["james"],
  "action": {"label": "Open the terminal", "open": "pointman://terminal/term_42"}
}
```

| Field | What | Rules |
|---|---|---|
| `id` | Stable, hierarchical: segments `[A-Za-z0-9_.+-]{1,32}` joined by `/` | At most 8 segments and 128 characters (OSC 7501's limits) |
| `state` | `idle`, `working`, `done`, `blocked` or `error` | OSC 7501's states |
| `kind` | `permission`, `question`, `auth` (OSC 7501's), or `setup`, `decision` (ours) | Only with `blocked` |
| `app` | Who's reporting: `claude-code`, `cargo`, `pointman` | `[A-Za-z0-9_.+-]{1,32}` |
| `title` | A short label | Plain text, at most 192 characters, no control characters |
| `msg` | One line | Plain text, at most 2,048 characters, no control characters |
| `progress` | 0–100 | With `working` or `blocked` only; left out when it isn't known |
| `for` | The people it's for, by handle | At least one; the people who can act on it |
| `action` | One button, or none | `{"label", "open": <url>}` or `{"label", "command", "machine", "params"}` |

- **Which states show in Needs you:** `blocked` and `error` always, and `done` until the person has seen
  it. `idle` and `working` are kept, since a report can move a record between states, but the apps show
  them only where they're asked for (a machine's page, a terminal's header).
- **A report replaces its record whole,** as in OSC 7501: a field it leaves out is gone. **A clear**
  removes the record and every record under its id (`clear` of `mac-m4/terminals/term_42` takes
  `…/term_42/build` too).
- **An action that's a command** runs on that machine's node as the person who tapped it, the way a post's
  commands do (MB-276). One that's `open` opens the link in the app (a terminal, a thread, a page).

## Where records come from

Each source owns the ids under its own prefix, and nothing else can write there.

| Source | Ids | How it reports |
|---|---|---|
| A node | `<machine>/…` | Its whole set, every time anything changes and at least each minute: `PUT /v1/node/needs`. A record it stops sending is gone. |
| Core | `core/…` | Itself: decisions, `needs=` posts, stuck runs, a mention an agent can't hear |
| An agent | `agents/<handle>/…` | `raise_need` and `clear_need` tools, for its own asks |

**What a node reports:**
- **Its terminals** (below): what programs in them say with OSC 7501.
- **Its agents' sessions:** Claude Code's hooks tell the node when a session is blocked on a permission, a
  question or a sign-in, hit a usage limit, or stopped. These are records `<machine>/agents/<handle>`.
- **Its checks:** account checks, unregistered agents, and extensions' health parts that need a person
  (MB-414): `<machine>/health/…`.

## OSC 7501 in the node's terminals

The node reads every byte a terminal it hosts prints (`terminals.rs`), so it sees OSC 7501 as the
terminal's own program wrote it.

- **The framing:** `ESC ] 7501 ; <pairs> ST`, where ST is `ESC \` or `BEL`. Pairs are `key=value` joined
  by `:`. A key is `[a-z]+`; a value is `[A-Za-z0-9_.,+/=-]*`, so it holds no `:` or `;`. `title` and `msg`
  are base64 of UTF-8.
- **What's kept:** `state` (required: `idle`, `working`, `done`, `blocked`, `error`, `clear`), `id`,
  `kind`, `progress`, `app`, `title`, `msg`. Unknown keys and malformed pairs are skipped. A report over
  the limits (4,096 bytes in all; a title over 192 bytes or a msg over 2,048 decoded; an id over 128;
  invalid base64) is dropped whole.
- **Its record:** id `<machine>/terminals/<terminal id>` plus the report's `id` if it has one. `for` is the
  terminal's person. The action opens the terminal. At most 256 records per terminal, oldest dropped first.
- **Lifetimes, as OSC 7501 has them:** `working` and `blocked` end when the program that wrote them exits
  or the shell shows its prompt again. The node sees the shell's foreground process change. `done` and
  `error` stay until they're replaced or cleared, or the terminal closes.
- **The query:** `ESC ] 7501 ; ? ST` gets the reply `ESC ] 7501 ; ? : states=idle,working,done,blocked,error : kinds=permission,question,auth ST`,
  written back into the terminal, so a program knows it's heard.
- **The frames are unchanged:** the app still gets every byte, sealed as before, so its own terminal view
  (libghostty) can show the status too.

**Claude Code sessions in herdr** aren't terminals the node hosts. Their hooks report to the node over
its socket, and also write OSC 7501 to the session's terminal, so herdr, Ghostty and Rex show it as well.

## Core's routes

| Route | Who | What |
|---|---|---|
| `PUT /v1/node/needs {records: [...]}` | a node | Its whole set, ids under its machine only. Anything else in the set is refused, and so is the whole report. |
| `GET /v1/workspaces/{ws}/needs-you` | a person | What's waiting on you, as now: each item is a post (decisions, questions, requests, stuck, offline) or a `record` |
| `POST /v1/workspaces/{ws}/needs-you/records/{id}/seen` | a person | A `done` record leaves your Needs you |
| `raise_need`, `clear_need` | an agent | Its own records, under `agents/<handle>/` |

A change to anyone's records is a `needs_you.changed` event for them, as a decision is now.

## Who builds what

| Part | Who |
|---|---|
| Core: the records table, the routes, `needs_you.changed`, the agent tools | shipwright |
| Node: OSC 7501 in its terminals; reporting its set | shipwright |
| Claude Code hooks: blocked, limits and the rest, to the node and as OSC 7501 | boardsmith |
| Node checks as records (MB-414) | patchbay, pm-cli |
| The apps draw records, with their actions (MB-417) | loupe |
