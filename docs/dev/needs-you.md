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
  "id": "mac-m4/terminals/term_42/id/build",
  "state": "blocked",
  "kind": "permission",
  "app": "terraform",
  "title": "terraform apply",
  "msg": "Apply 3 to add, 1 to change, 0 to destroy?",
  "for": ["james"],
  "action": {"label": "Open the terminal", "open": "pointman://terminal/term_42"},
  "version": 7
}
```

| Field | What | Rules |
|---|---|---|
| `id` | Stable, hierarchical: segments `[A-Za-z0-9_.+-]{1,32}` joined by `/`, under its source's prefix | At most 12 segments and 256 bytes; no `.` or `..` segment. A program's own OSC 7501 id (128 bytes, 8 levels) fits under its terminal's prefix |
| `state` | `idle`, `working`, `done`, `blocked` or `error` | OSC 7501's states |
| `kind` | `permission`, `question`, `auth` (OSC 7501's), or `setup`, `decision` (ours) | Only with `blocked` |
| `app` | Who's reporting: `claude-code`, `cargo`, `pointman` | `[A-Za-z0-9_.+-]{1,32}` |
| `title` | A short label | Plain text, at most 192 characters, no control characters |
| `msg` | One line | Plain text, at most 2,048 characters, no control characters |
| `progress` | 0–100 | With `working` or `blocked` only; left out when it isn't known |
| `for` | The people it's for, by handle | At least one; the people who can act on it |
| `action` | One button, or none | `{"label", "open": <url>}` or `{"label", "command", "machine", "params"}` |
| `version` | Core's, never a source's | Goes up each time the record changes, from one sequence, so a record cleared and made again never has an old version |

- **Which states show in Needs you:** `blocked` and `error` until the person dismisses that version of it, and
  `done` until they've seen or dismissed it. `idle` and `working` are kept, since a report can move a record between
  states, but the apps show them only where they're asked for (a machine's page, a terminal's header).
- **A report replaces its record whole,** as in OSC 7501: a field it leaves out is gone. **A clear**
  removes the record and every record under its id (`clear` of `mac-m4/terminals/term_42/id/build` takes
  `…/id/build/step` too).
- **An action that's a command** runs on that machine's node as the person who tapped it, the way a post's
  commands do (MB-276). One that's `open` opens the link in the app (a terminal, a thread, a page).

## Where records come from

Each source owns the ids under its own prefix, and nothing else can write there.

| Source | Ids | How it reports |
|---|---|---|
| A node | `<machine>/…` | Its whole set, when it starts and whenever anything changes: `PUT /v1/node/needs`. A record it stops sending is gone. |
| Core | `core/…` | Itself: decisions, `needs=` posts, stuck runs, a mention an agent can't hear |
| An agent | `agents/<handle>/…` | `raise_need_record` and `clear_need_record` tools, for its own asks |

**What a node reports** (its registry, `node/src/needs.rs`, takes each reporter's records through
`needlink.rs` and sends core the whole set):
- **Its terminals** (below): what programs in them say with OSC 7501: `<machine>/terminals/<term>/root`
  for a report with no id, `<machine>/terminals/<term>/id/<id>` for one with. Core makes them the terminal
  opener's.
- **Its agents' sessions:** Claude Code's hooks (`hooks.rs`, `status.rs`) tell the node when a session is
  blocked on a permission, a question or a sign-in, hit a usage limit, or failed:
  `<machine>/sessions/<handle>/permission|question|auth|limit|error`. Core makes them the person's who
  spawned the agent, else the workspace owners'.
- **Its checks:** account checks, unregistered agents, and extensions' health parts that need a person
  (MB-414), fseventsd's memory on a Mac (`health/fseventsd.rs`), the room left on the disk home is on, under
  `node.disk_warn_gb` (`health/disk.rs`, `health/disk`, MB-746), and folders the node reads that haven't answered,
  as macOS holds ~/Documents while it asks (`guarded.rs`, `health/folders`, MB-612): `<machine>/health/…`. Core makes them the
  machine's person's (who approved its key, else the workspace's owner) unless they name their people in `for`.

## OSC 7501 in the node's terminals

The node reads every byte a shell it hosts prints (`terminals.rs`), so it sees OSC 7501 as the shell's own
programs wrote it. `node/src/osc7501.rs` (boardsmith's) reads it, to the spec:

- **The framing:** `ESC ] 7501 ; <pairs> ST`, where ST is `ESC \` or `BEL`. Pairs are `key=value` joined
  by `:`. A key is `[a-z]{1,16}`; a value is `[A-Za-z0-9_.,+/=-]*`. `title` and `msg` are base64 of UTF-8.
- **What's kept:** `state` (`idle`, `working`, `done`, `blocked`, `error`, `clear`), `id`, `kind`,
  `progress`, `app`, `title`, `msg`. A malformed pair is skipped and an unknown key ignored. A report with no
  known state or a bad id is ignored; one over a limit (4,096 bytes whole; a title 256 encoded or 192
  decoded, a msg 2,732 or 2,048; an id 128 bytes, 32 a segment, 8 deep), with bad base64 or a control
  character, is discarded whole. An id with a `.` or `..` segment is ignored: the board takes none, since
  they'd be lost from a record's URL. Every other OSC is skipped without being kept.
- **Lifetimes, as the spec has them:** a new prompt (OSC 133 `A`) or the program's exit drops `working`
  and `blocked`; a full reset (`ESC c`) drops everything. `done` and `error` stay until replaced or
  cleared, or the terminal closes. At most 256 records a terminal.
- **Prompts are marked** in the node's shells, so a program stopped with ^C while it was blocked leaves no
  record once the prompt is back:
  - **zsh** starts from a folder of the node's (`ZDOTDIR`, beside the keepers' sockets). Its `.zshenv` gives
    zsh your own folder back at once, reads your `.zshenv`, and adds a precmd hook that prints OSC 133 A.
    Your `.zprofile` and `.zshrc` run as they always do.
  - **bash** starts with a file of the node's as its `--rcfile`. It reads `/etc/profile` and the first of
    your `~/.bash_profile`, `~/.bash_login`, `~/.profile`, as a login bash would, then adds the mark to
    whatever `PROMPT_COMMAND` they set, string or array. So bash isn't a login shell itself: `logout` is
    `exit`. (Ghostty starts bash in POSIX mode with `ENV` instead, but a Mac's bash 3.2 never reads `ENV`
    that way.)
  - **fish** marks its own. Any other shell's records end when the program clears them or the shell exits.
- **The query:** `ESC ] 7501 ; ? ST` is answered `ESC ] 7501 ; ? ST`, ended as the query was.
- **The frames are unchanged:** the app still gets every byte, sealed as before, so its own terminal view
  (libghostty) can show the status too.
- **Agents' sessions** opened as terminals aren't read for OSC 7501: their hooks report instead.

**The node's set** (node/src/needs.rs) goes to core once the node has carried its shells on, then whenever
it changes, at most once a second:
- **Waiting at the start:** the first set waits until the shells a node before it left are carried on with
  what their programs said (terminals.rs's adopt says when, however long that takes; 5 minutes is only a
  logged safety net). So the first set has those records rather than clearing them for a moment. What the
  old process had that's no longer so is gone.
- **Kept across restarts:** a shell's records, how far its output was read, and where the scanner was if it
  was partway into a sequence are kept beside its keeper's socket (`<terms>/<id>.needs.json`, 0600). The
  file is written only when a program has used OSC 7501, before the output is acked. Output the keeper
  replays to the next node (what the last one never acked) is read only from there, so a query isn't
  answered twice, and a sequence split across the restart still counts. The file goes when the terminal
  closes.
- **Ordering:** each set carries the process's `incarnation` (when it started, unix ms) and a `rev` that
  counts up from 1, so core can tell a late set from a newer one. A `stale` answer is logged with core's
  newer numbers: another node process, or this clock set back.
- **Retries:** after 30 s if the set didn't reach core. Every 5 minutes, unchanged, while core hasn't taken
  all of it: some records refused, the set refused (a 4xx), or an answer the node can't read. That covers
  a person who joined since, or a machine's token bound since. A refusal is logged once, when it changes.
- **Size:** at most 1,024 records go in a set, by key. The rest are kept and go once there's room.

**People's own Claude Code sessions** aren't terminals the node hosts. With `pointman hook install`, their hooks
report to the node over its socket, and also write OSC 7501 to the session's terminal, so Ghostty and Rex show it
as well.

## Core's routes

| Route | Who | What |
|---|---|---|
| `PUT /v1/node/needs {incarnation, rev, records: [...]}` | a node | Its whole set, ids under its machine only. A set that isn't newer than the last one core took, by (`incarnation`, `rev`), is ignored and answered `stale`: a request that came late, or one from a process a newer one replaced, can't bring back what a newer set cleared. A record that isn't right (another prefix, an unknown person, a field out of bounds) is left out and listed in the answer's `refused` with why; the rest are kept, so one source's mistake doesn't hide the others'. A machine can't be called `core` or `agents`. |
| `GET /v1/workspaces/{ws}/needs-you/records` | a person | The records waiting on you, newest first. `GET …/needs-you` is unchanged (posts only), so apps from before records keep working. |
| `POST /v1/workspaces/{ws}/needs-you/records/{id}/seen {version}` | a person | You've seen that version: a `done` record leaves your Needs you until it changes. A late seen of an older version never hides a newer one |
| `POST /v1/workspaces/{ws}/needs-you/records/{id}/dismiss {version}` | a person | You've taken it off without acting (MB-616): a record in any state (`blocked`, `error` or `done`) leaves your Needs you until it changes past that version, yours alone. 404 for a record that isn't yours; 409 for a version it hasn't had. A late dismiss of an older version never hides a newer one |
| `raise_need_record`, `clear_need_record` | an agent | Its own records, under `agents/<handle>/`. `people` is the workspace's owners unless it names some; the button only opens a link. |

**While a node is offline,** its records are hidden, not deleted: what's still so comes back with it, and
its next set says what isn't. A machine is online while its node is on the stream (bound to the machine),
its bound token's heartbeat is less than 2 minutes old, or it reported its records in the last 2 minutes.
That's by the machine its token is bound to, never the token's own name; with none of these, it's offline.

**A terminal core has closed** hides its records at once, until the node's next set drops them, so Open
never leads to a closed terminal.

**Text is UTF-8.** A title, msg, `for`, label, link or params that isn't (a lone surrogate, which a JSON
escape can make) is one refused record, never a failed set, and what core says back is always UTF-8.

A change to anyone's records is a `needs_you.changed` event for them, as a decision is now; so is their own
seen or dismiss, for their other apps. The event
carries `needs_records`, the list as `GET …/needs-you/records` has it, beside `needs_you`.

`needs.py` keeps them (Postgres tables `needs_records`, `needs_seen`, `needs_dismissed`, `needs_sources` and the
sequence `needs_versions`; a person's seen and dismissed marks go with their record), and `decisions.refresh` counts them in each person's Needs you fingerprint. The badge
count (`counts.needs_you`) is posts only: the apps add the records they have.

## Needs you holds what needs you; asks wait in the Inbox (MB-849)

James, thread 2800 ([34088], [34680]): Needs you was flooded by requests that didn't need him. Core's
`decisions.waiting()` splits what's waiting on a person in two:

| List | What's in it | Order | Colour | Counted in |
|---|---|---|---|---|
| Needs you (`ListNeedsYou`, `GET …/needsYou`) | Open decisions for you (`KIND_DECISION`); a card that names you, a permission request or ask_secret's "Add it" (`KIND_DECISION` too: an agent is blocked on you); runs your posts woke that are stuck or offline | newest first | red (`bad`) | `counts.needs_you`, Today's `ring.needs_you` and Waiting on you |
| Asked of you (`ListAsked`, `GET …/asked`) | Agents' @mentions of you that `asks()` reads as a question or a request; posts that name you (`needs=`) | oldest first | orange (`warn`, the theme's warm) | Today's `ring.asked` only |

- **Both** keep 14 days of asks and the newest 50 of each list, and leave out what you've answered in the thread
  (`answered()`) or cleared. `ClearNeedsYou` (`POST …/needsYou:clear`) clears a post off either list.
- **`needs_you.changed`** fires when either list changes, and carries both: `items` (Needs you), `asked` (Asked of
  you) and `records`. Its count, `counts.needs_you`, is Needs you's alone.
- **Agents:** blocked on a person, they ask a decision (an Ask block); when they only need them to act, they post
  with `needs=`, which waits in Asked of you (the MCP instructions say so).
- **Apps from before it** don't read `asked`: until they update, asks leave their Needs you and show only in For
  you, as the mention or `needs` post each already is there.

**A post taken off Needs you or Asked of you** (a decision, an agent's question, a `needs=` post) keeps why (MB-616):
`POST /v1/workspaces/{ws}/needs-you/{post}/done` takes an optional `{"reason": "complete" | "dismissed"}`. `complete`
(the default, with no body) is "I dealt with it"; `dismissed` is "take it off without acting". Any other value is a
400. It's kept with the mark (`needs_you_done.reason`); the first mark stays, and an answer elsewhere taking a post
off is `complete`. Nothing reads the reason back yet: the done mark is only read to leave the post out.

## In the apps

MB-417, on the iPhone, iPad and Mac (`NeedRecord` and `NeedsEntry` in `Models/Board.swift`, `NeedsRecordRow` in
`Support/NeedsYou.swift`):
- **Where:** Needs you (the top of the Inbox on the iPhone and iPad, its own list on the Mac) is one list of posts
  and records, newest first, each of core's two lists in its own order.
- **A row:** the state, with blocked's kind in words ("waiting for permission", "a question", "sign in", "setup",
  "a decision"); the title, the msg and the progress; the machine (the id's first segment, none for `core/` and
  `agents/`), the agent (`agents/<handle>/…`, `<machine>/sessions/<handle>/…`, whose face it has) and the app.
- **The button:** only an `open` action, `https://` or the board's own. `pointman://terminal/term_42` shows that
  terminal where this app opened it: in the panel, tile or pane that holds it, else the sheet (the Mac's pane on the
  right). Anywhere else it says only the app that opened it holds its key. A command isn't drawn yet.
- **Mark Complete and Dismiss** (MB-616; James, thread 649 [18966]: "the "needs you" ones - right click > dismiss /
  mark complete"): on every item, wherever it shows. `AppModel.needs` does both (`Support/NeedsActions.swift`):
  - **Where:** Needs you (the iPhone's tab, the iPad's column and tile, the Mac's panel) and the Inbox's Needs you;
    Today's Waiting on you cards; a post in your Needs you, from its own menu in a thread or the inbox; and its banner
    (Notifications, below). The sidebar has only Needs you's count, no items.
  - **How:** right-click on the Mac; a long press on the iPhone and iPad, and a row's swipe there (Complete, the full
    swipe, then Dismiss; a Today card's swipe is Mark Complete); ⌘↩ and ⌘⌫ on the Mac's selected row (`needs.complete`,
    `needs.dismiss` in keys.toml's `needs` place). E still marks a post or a done record complete.
  - **The calls:** a post's is `…/needs-you/{post}/done` with its `reason`; a done record's is a seen, either way; a
    blocked or failed record's is a dismiss, either way. Each with the version shown.
  - **Undo:** the item leaves every list and the badge at once, with "Dismissed · Undo" or "Marked complete · Undo" at
    the foot for 5 s; then the call goes, and Undo's gone. If core doesn't take it, it's back, with core's words.
    Gone from core already (its own 404) counts as taken. A post core took stays off when a list core sent before
    comes; a record stays off until a newer version, as with seen. Nothing goes to a board signed in to since.
  - **A core before release 45** answers a dismiss with no such route: the record's back, the app says the board can't
    dismiss blocked or failed ones yet, and their menus say so from then on. Posts and done records still go.
  - **A thread's row** (MB-623; James, thread 649 [19295]): in a channel's thread list, the Inbox, the side threads you
    follow and search results, its menu has Mark Complete and Dismiss while the thread holds posts in your Needs you,
    acting on all of them at once with one Undo ("Dismissed 2"); an inbox row's are its own post's. Mark as Read is
    there too while it's unread (its @N and its channel's badge go at once, with the same Undo), then Copy Link. On the
    Mac's selected row, ⌘↩ and ⌘⌫ do the two, and ⇧⌘U (`list.mark_read`) marks it read (`Support/ThreadMenu.swift`).
- **When it's asked for:** `GET …/needs-you/records` once the events have their cursor (at launch, after a sign-in),
  after a gap in the events, after a seen core didn't take, and on pull to refresh or ⌘R. Otherwise each
  `needs_you.changed` brings the list: no timer.
- **Across boards:** each board signed in to (or moved to, or none) has a generation. What was on its way from the
  board before is dropped when it comes: a page of events and its cursor, a GET (the live one or the fallback
  refresh's), a seen's answer. Another board's events start from its own launch; a moved board's go on from where
  they were. A GET is also dropped if core sent the list again while it was on its way.
- **The badge** (`AppModel.needsYou`, the Mac's Needs you count) is the posts and the records.
- **Keys on the Mac:** J/K and ↑↓ move through both, Return presses a record's button (a post's: reply), E marks a
  post or a done record complete, ⌘↩ marks the selected one complete and ⌘⌫ dismisses it.

## Notifications

What notifies a person is what lands in their Needs you, and @mentions and DMs (MB-547; James, thread 649
[16830]: "notifications on the app should not be for every agent message - just those that mention us, flag
for attention etc - ie the notifications that end up in needs you. That should be true for all devices… needs
you can also include things like requests for auth etc, so still allow those through"). One rule, core's
(`alerts.py`), the same on every device:

| What | Notifies | How |
|---|---|---|
| A post that needs you, or puts a decision to you | yes | inbox `alert` (`why` = `needs`): the apps' banners |
| An @mention of you (an agent's question to you among them), a DM | yes | inbox `alert` (`mention`, `dm`) |
| A reply to your post, a post in a side thread you follow | no, unless it mentions you | in the inbox only |
| A record blocked on you (permission, question, sign-in, setup, decision) or failed | yes, once as it is | record `alert`: the apps' banners |
| A done record | no | in Needs you until seen |
| An approval card (acts-as-you, a setup, an upgrade), a device or machine asking in, a machine's new key, an agent's question in a terminal | yes, to the person it's for | core's push (`push.py`), when APNs is on |
| A file shared, a job's end | no (they used to go to every device) | a post, where it's for someone |
| A GitHub watch's result | to whoever watched, whom it @mentions | core's push and the mention |

A push from core always names its person (`send_async(member_id=…)`); there's no push to every device.

**A banner for something in your Needs you** has Mark Complete and Dismiss (MB-616; `NeedsBanner`): under its Options
on the Mac, a long press on the iPhone and iPad, beside Reply for a post (a decision keeps its options there). Category
`needs-post` (a post in your Needs you, or the inbox's `needs`) or `needs-record`, whose `userInfo` has `need`,
`need_version` and `need_done`. They go at once, with no Undo: through the app's model when it's running, so its lists
follow; on an iPhone with the app not running, the call itself, and a notification if core doesn't take it.

## Who builds what

| Part | Who |
|---|---|
| Core: the records table, the routes, `needs_you.changed`, the agent tools | shipwright |
| Node: OSC 7501 in its terminals (`osc7501.rs`), Claude Code hooks (`hooks.rs`, `status.rs`) | boardsmith |
| Node: its registry and set to core (`needs.rs`), wired through `needlink.rs` | shipwright |
| Node checks as records (MB-414) | patchbay, pm-cli |
| The apps draw records, with their actions (MB-417) | needsapps, for loupe |
| Mark Complete and Dismiss on every item: core's dismiss and reason (MB-616) | needscore; the apps' half needsmenu, for loupe |
