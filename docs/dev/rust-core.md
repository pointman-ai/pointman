# The Rust core

Core's `/v1` calls are moving to Rust one call at a time. `crates/pointman-core` answers them beside the Python core,
on the same Postgres, and Caddy chooses the core for each call. Python stays the whole of core until a call moves,
and any call can move back.

| Part | How |
|---|---|
| Server | axum 0.8 on tokio; the binary is `pointman-core-rs` |
| Database | tokio-postgres with a deadpool pool (8 by default, `MB_DATABASE_POOL`) on `MB_DATABASE_URL`, direct like Python's |
| Paths | each call's door from the protos (`pointman_client::doors`), the same as Python's `typed/doors.py` |
| JSON | protobuf's standard JSON through `pointman-types`, whole numbers as integers (Python's `jsonout.as_json`) |
| Sign-in | the `tokens` table by the token's sha256, the same rate limits and refusals (`server/v1/common.py` `caller`) |
| Callers | `options.proto`'s `callers` against the token's kind, as `typed/routes.py` checks them |
| References | every named Ref in an answer gets both halves (`typed/refs.py` `fill`) |
| Errors | `{"error": {code, message, …}}` with Python's status and code |
| Writes | one transaction that takes Python's writer lock first, with its `FOR UPDATE` reads and audit rows; rows' JSON as Python's `json.dumps` writes it (`py.rs`) |
| Themes | checked by `crates/pointman-themes`, the node's checks too, against `themes/schema.toml` |
| Schema | `src/messageboard/server/schema.sql`, which both cores read. Beside Python, Rust changes none; with `--schema` (a board with no Python core) it applies it at start under the writer lock and seeds a fresh board (init.rs). Either way it checks the tables and columns its calls use, and refuses to start without them |
| Which core | every answer carries `x-pointman-core: rust` (Python's: `python`) |
| Timing | `Server-Timing`'s `db` (time and statements) and `total`, as Python's ServerTiming writes them (timing.rs): the call's connection and write transaction time each statement, as pg.py `_timed` does |

## Running it

```
pointman-core-rs --database-url "$MB_DATABASE_URL" --listen 127.0.0.1:8788 --themes ./themes
```

`--schema` makes it the board's schema owner: it applies schema.sql, seeds an empty board (workspace 1, #general, its owner: MB_OWNER, else $USER; Python's own seed takes the first word of the account's full name (gecos) instead, so a launcher passes MB_OWNER to pick the handle), and refuses a board that needs Python's flatten.py or db._migrate_data's backfills (no `migrate_data` row in core_moves_done). `--data <folder>` is a board on this machine alone (local.rs), and implies `--schema`: the folder (0700) holds its
`secret` (made as Python's), `blobs/`, and its Postgres in `postgres/`, which it starts as its child (initdb with C collation, the
socket in the folder, no port) from `MB_POSTGRES_BIN`, else `postgres/bin` beside the binary, and stops with a fast shutdown when it
stops. A second core on the folder is refused while one runs (a lock on `lock` there); a Postgres left running by a killed core is stopped at the next start. `database-url` there is the board's database: a Python core
beside it gets `MB_DATABASE_URL` from it, `MB_DATA=<folder>`, `MB_STREAM=1` and `MB_CORE_WAKES=1` (it isn't embedded, so they're off unless set). It listens on a
loopback address only (a local board has no sign-in in front of it). `--node-token <machine>` makes the node's token on
the board's first start, as `POST /v1/me/nodes` makes one (the machine's own robot member, a daemon token bound to the
machine, the machine its owner's), into `node-token` (0600); only its hash goes into the board, and it's never made again,
whether or not the file is still there. A file whose token the board doesn't know (a first start stopped between the file
and its commit) is made again; `pointman up` has the core check it this way until its node is on the board.
`--vault-key <key>` with it (base64 of the node's X25519 key for secrets, which `pointman core run --once` sends) is
written approved in the same transaction, so the node keeps its owner's settings and secrets can be sealed to it with no
device paired to approve it; a key sent later waits for a person, as on any board.
`--themes` is the built-in themes' folder, with their schema.toml (./themes unless given): it refuses to start
without it. Its first line on stdout is `listening http://<address>`. `GET /v1/_core/calls` lists the calls it answers, by their
full method names; it stops on SIGTERM. It writes one line per call to stderr: `signed call: <METHOD> <path> <status> <ms> ms member <id>` for an
agent's call the board forwarded, else `call: <METHOD> <path> <status> <ms> ms from <address> <core>`, the address it
came from (Caddy's, or the board's for a stream call it relayed) and `rust`, or `python` when it passed the call on.

## Adding a call

1. Write it in its service's module, reading and writing the tables as Python does. A write takes Python's writer
   lock (`pg_advisory_xact_lock(0x6D62)`) first in its transaction. A call with a `workspace` checks its rules, then
   `call.workspace(&req.workspace)` (workspace.rs: membership and role, Python's 404s), and gives its answer's cards
   with `linked::linked` (members named only to readers who may see them, files, machines, extensions, calls, jobs,
   approvals, secrets).
2. Add it to `CALLS` in `lib.rs`, and its tables and columns to `SCHEMA`.
3. Run its Python tests against Rust (`MB_TEST_CORE=rust`), and compare both cores' answers for the cases the tests
   don't cover.
4. Add it to the hosted edge's `rust-calls` (`crates/pointman-core/rust-calls`, `MB_RUST_CALLS`) in its own commit (`"~^<METHOD> <path regexp>$" yes`); that
   commit is what moves it.

## Agents' tool calls

An agent's MCP tool call for a call in `rust-calls` goes to the Rust core too (`typed/rust.py`: POST, PATCH, GET and
DELETE, a GET's and a DELETE's request in its query), from the board straight to board-rs on the `cores` network
(`MB_RUST_URL`, `MB_RUST_CALLS`). The call is made as the agent the board placed it on (`identify` in
`server/mcp_tools.py`), not the token's member, so the board says which in `X-MB-As`: `<member>.<unix time>.<hex
HMAC-SHA256>` under `derive("x-mb-as/v1")`, over the token's sha256, the member, method, path, body's sha256 and time.
The Rust core (`auth.rs` `claimed`) refuses a header that doesn't check or is over 30 s old (401), or that names anyone
but an agent (403), and counts the call in the agent's own bucket. It never passes a signed call to Python over HTTP: it
answers 409 `to_python` and the board runs it itself. The board runs it itself otherwise only when board-rs refused the
connection; anything else is the tool's error, as a create can't be sent twice. Caddy drops a client's `X-MB-As`,
Python's routes refuse one, and nothing logs it.

## The stream

`/v1/stream` (docs/dev/stream.md) opens on the Rust core too (`stream.rs`), which keeps a WebSocket of its own to
Python's core behind each, its leg, and passes every frame on as it came, either way. Python's stream serves it
whole, in its own memory: who's on the stream, the job list, the terminals', panes' and calls' relays.

- **The leg is the client's own request,** dialled before the client's handshake is answered: its token,
  `X-Forwarded-For` (the address it came from, where no proxy said), `X-MB-Conn` and `User-Agent`, to `MB_PYTHON_URL`.
  What Python refuses (a token that isn't a node's or an app's, a ninth stream for one token, a board that moved) is
  refused with Python's status and body, and with `X-MB-Moved-To`, so a node hears where its board went (a 410).
  While Python refuses the connection (a restart) a new stream is held and the dial tried again, for 15 s
  (`MB_STREAM_HOLD`, in seconds), as Caddy holds one; after that it's a 503, and the client tries again.
- **`X-MB-Stream-Serves`** on the leg says which kinds of frame the Rust core serves itself on that stream, for
  Python to leave to it: `<kinds>.<unix time>.<hex HMAC-SHA256>`, the kinds sorted and joined with commas, signed
  under `derive("x-mb-stream-serves/v1")` over `x-mb-stream/v1`, the token's sha256, `node` or `app`, the kinds and the
  time, a line each. A stream with no header is Python's alone, as before.
- **A kind moves with a line in the hosted edge's `rust-stream` (`crates/pointman-core/rust-stream`),** `<node|app> <kind>`, in its own commit. The Rust core
  (`MB_RUST_STREAM`) looks at the file every 2 s, with no reload, and closes the streams whose kinds changed (1012):
  they reconnect with the new ones in their header. A kind this build doesn't serve is never said to Python.
- **`calls`:** a `call` frame for a call `rust-calls` names (`MB_RUST_CALLS`, the list Caddy routes by) is run on the
  Rust core's own routes, as Python's `run_call` sends it there today: the same headers kept, the stream's token,
  `X-MB-Conn: stream:<conn>:<session>`, at most 512 at once for a node and 64 for an app (429), an answer over 8 MiB
  a 413. Every other call (`/mcp`, one Python answers), a call before Python's welcome, and one Python would refuse
  (a number out of bounds) goes to the leg as it came. Replies come in any order, as they always could. Calls still
  running when the Rust core stops get 5 s to finish.
- **`pushes`** (a node's; `pushes.rs`): the Rust core sends the node its `vault`, `notes`, `syncs`, `config` and
  `themes` frames, woken by the feed (`mb_vault`, `mb_notes`, `mb_syncs`, `mb_events`), and Python sends that stream
  none. They start at the node's hello and are held until Python's welcome has gone to it. Pushes that fail (the
  database went) close the stream with 1012: the node reads what it missed as it connects again. Which node keeps a
  person's settings is `person_config.nodes_of`'s rule in one statement (`keeps`): a core on its own Postgres, where
  any node of an unapproved machine keeps them, isn't covered, as it runs no Rust door. A node's workspaces are read
  again every 300 s (`MB_STREAM_RECHECK`). After the feed reconnects, each of vault, notes and syncs is sent once.
- **A leg that ends closes its stream:** with Python's own close code and reason (4400, 4403, 1009), or 1012 when
  Python went without one (a restart). The leg is never dialled again behind an open stream, since Python's hello went
  with it: the client reconnects, as it does to Python. Stopping the Rust core drops its streams without a close.
- **Pings:** the Rust core pings each client every 20 s and drops one that hasn't answered by the next (`MB_STREAM_PING`,
  in seconds), as Python's server does (`stream.keepalive`); Python hears with the leg. A client that doesn't take a
  frame in that time is dropped the same way, and a message over 16 MiB (uvicorn's limit) closes its stream.
- **Caddy sends every stream here** (the hosted edge's `@stream`), and to Python when the Rust core is down:
  those streams are Python's whole until they next reconnect, which may be hours. So Python keeps serving every
  kind of frame itself: a kind that moves to the Rust core never takes Python's own handling of it away. To switch
  back, revert that block and deploy; the streams open then stay on their legs until `docker compose restart
  board-rs` drops them.
- Two lines a stream, in board-rs's log. Once Python has welcomed it: `stream: <node <machine>|app> from <address>
  open, serves <kinds|nothing>` (the machine as the node's hello named it). When it ends: `stream: <node|app> from
  <address> <seconds> s closed <code>` (0: the client went).

## Not the same yet

- A moved board (core_move, `pointman core move`): Python answers every request 410 with where it went; Rust, every
  call whose token it knows (a call with none, or an unknown one, is Rust's 401). A write's refusal while moving is
  the same in both (409 `moving`), read under the writer lock. Rust reads `core_move` in every call's token lookup;
  Python's `pg.move` keeps what it read for 5 s, so Rust answers 410 up to 5 s sooner.

- Which nodes are on the stream, and the harnesses each has, are in Python's memory; Python copies them to
  `node_streams` (server/node_streams.py) for Rust, each row under its core's id (`MB_CORE_ID`). A cell provisioned
  before that id existed keeps its hostname as its id, so its old rows stay until it's provisioned again: clear them
  (`DELETE FROM node_streams WHERE core <> 'core-<cell>'`) before any of that cell's calls go to Rust.
- An open pane's state, format and title are what Python's relay holds (panes.py `Relay`, in its memory); Python
  copies them to `pane_live` (server/pane_live.py) when one changes, and ListPanes reads a pane's newest row. A pane
  with none reads as Python's with no relay entry: opening, with its own row's format and title.
- A node.updated's node on the stream (event_nodes.rs): its `lastSeenAt` is the newer of its heartbeat and its hello,
  where Python's moves with every frame it sends (kept only in its memory). A heartbeat value pydantic would coerce
  (a number as text) goes to Python.
- **What only Python answers goes to Python,** decided before Rust writes anything: the request as it came, to
  `MB_PYTHON_URL` (`http://board:8787` in compose), and Python's answer back as Python's (`x-pointman-core: python`).
  Each is one line in Rust's log, `to python: <Method> <path>: <case>`. The cases: a card only Python makes (the
  github extension's; a workflow's, pane's, Needs-you record's or terminal's, which no job
  names; a file's with a bucket stream link: a video, audio, usdz, document or file over `CACHE_MAX_BLOB_MB`, 16 MiB
  unless set, when `MB_STORAGE` is s3 and Rust hasn't the bucket's `MB_S3_*` keys to sign it, bucket.rs), at work: two sessions last seen in one item's
  channel (Python gives the item to one of them, by an order Postgres doesn't promise) or a page's `after` in digits
  past ASCII, an item card whose category Python's enum hasn't, cancelling job 2 of an agent's
  move (agent_moves.ended makes job 3 with the workspace's MCP servers sealed to its machine), cancelling a
  finished part of a split render (splits.py brings its render up to date), and creating a job of a built-in kind
  (its params' own rules are protovalidate's), one given more than its kind, params and machine's name, one whose
  params break their JSON Schema in a way Rust can't word as Python's jsonschema does (more than one problem, a
  keyword past the common ones, a float or a non-ASCII string in the words), a split's frames that aren't ASCII
  text, or a request_id whose first answer wasn't a job. Devices and apps: registering a device that's in at once
  (its arrival is a push from Python's process), a join that replaces a key on the same sign-in (its layouts carry
  over), signing out an app with terminals open (Python's streams close them), and a signed payload serde reads
  otherwise than `json.loads`. Closing a visit from a search whose words aren't ASCII (search.py keys them with
  Unicode's `\w`), a page's `after` in digits past ASCII, and PublishDocs before the board's owner is a member
  (db.owner_member makes one). Run events, timings, the telemetry layout and its events, and the audit: a run's log
  attached in place of another (Python drops the old one's bytes from storage), a layout naming a panel that isn't
  the board's own (extensions' panels are in Python's registry), a run's words read when the board has no owner yet
  (Python makes one), an audit target that's a workspace or a secret (only Python's refs fill name them) or a detail
  a Struct holds otherwise, a day in year 1 or 9999 (datetime's edges), a digit past ASCII or a number past 64 bits
  where Python's `\d` and int() read one (page.after, a board call's channel), and a NUL that Postgres refuses in a
  text Python doesn't clean.
- ListMoves for an initiative given by its name (a slug, with its own length and pattern rules) goes to Python.
- DiscussTask and DiscussEpic for an item with no channel yet go to Python: making one posts its first post, and the
  Rust core never posts. Like Python's, Discuss checks no writer role: a guest can read an item's channel once someone
  has made it, and only making one refuses a guest.
- MoveTask naming an epic in the project the task is in already goes to Python: it's a parent change, an UpdateTask's.
- CreateTask, CreateEpic, UpdateTask and UpdateEpic make only what Python would: whatever Python refuses goes to it, so
  its words are its own, and so do a sprint, a milestone or `x`. Under the writer lock, a slug taken since or a parent
  that would put an item under itself rolls back and goes to Python (`hand_over`). A body whose words text_refs.rs
  doesn't read as Python does goes to Python too.
- TransitionTask, TransitionEpic and UndoMove make no move that closes an item, nor any in an auto-mode project: those
  go to Python, decided under the writer lock (`hand_over`), since items.py `after_move` may close the parent or tell
  agents what's ready, which posts. So does a move with an outcome or a duplicate's original, a reason whose words
  text_refs.rs doesn't read as Python does, a state named past ASCII (Python's lower()), and an UndoMove of a project's
  or an initiative's move. A transition's evidence is kept on its move in the same transaction (Python's typed layer
  writes it in a second one); both send the same events.
- **ListApprovals goes to Python while one of the caller's newest 100 cards would change as it's read**
  (approvals.py `current`): a pending card past its expiry (Python ends it, and a setup card's spawn), or an approved
  one, live only while its token is in Python's memory. A `pm` read card is approved for up to 12 h.
- **GetChannel with `include_available`** (whom the reply box suggests for @) goes to Python, which ranks them from
  its registry. Rust draws the rest: the channel, who's in it, its status lines, posts, pins and runs. A face's
  `until` is the core's own clock plus two minutes, so two cores' answers differ there by the time between them.
  ListChannelFiles goes to Python for a note whose timecode isn't a number, the status lines for an `expect_by` that
  isn't a number, a `waiting_on` that isn't member ids or a node never seen, and ListUnreadMentions for a cursor in
  digits past ASCII or 64 bits.
- The read-state writes hold the writer lock, which Python's take without (one autocommitted statement each): the
  rows and the events their triggers make are the same.
- **CreateChannel with a first post** (blocks), or with what a post carries (needs, waiting_on, expect), goes to
  Python: the post is CreatePost's whole path. Rust makes a channel without one, and a `request_id` keeps its answer
  as Python's `once` does (a ChannelOut), so a retry on either core answers what the other made. UpdateChannel goes
  to Python when update_mask names a name it doesn't give (/v1's model refuses it there).
- **A node reading its owner's Needs you or records** (`Pointman-Reads-As: owner`) goes to Python, as its events do:
  Python keeps the read in the audit (`node.read_as_owner`). Rust answers ListNeedsYou and ListNeedRecords for
  everyone else.
- ListNeedRecords hides a node's records while it's offline as needs.py does, counting a node on the stream only while
  its heartbeat is fresh (its `node_streams` row, as above). A record whose button opens a channel link with a
  character past ASCII goes to Python, whose `\d` and `\w` read some of them as digits and word characters.
- **ListEvents** (events.rs) draws the kinds in its `DRAWN`; a page holding any other kind its reader can see goes to
  Python whole, from the request's own `after`, even after Rust has waited, so nothing is dropped or sent twice. Its
  long poll wakes from `mb_events` on the core's one LISTEN connection (feed.rs, `MB_DATABASE_LISTEN_URL` when the
  database URL is PgBouncer's), holds no connection of the pool while it waits, and answers at once on SIGTERM.
- A call whose posts Rust draws (posts.rs) goes to Python when one has what Rust doesn't draw: a ref to a workflow, a
  workflow run, a pane, a terminal, a milestone, a sprint or a Needs-you record; a board address kept as a link, or a
  link that isn't https; a meta, block row or question's options that aren't what Python writes; a drawn record's
  value that isn't text. Needs you goes there too for a run whose machine's node was never seen.
- ListPosts of a task's posts (`task`) goes to Python (v1/items.py `item_posts`) until tasks' calls move; a
  channel's and a thread's are Rust's, as are GetPost and ListPostPins.
- DeletePost of a post whose runs kept logs goes to Python, which drops the logs' bytes from storage at once
  (`collect_logs`); Rust would leave them for the hourly prune, and a signed link would serve them till then. An emoji
  that's only whitespace goes to Python too (board.py refuses it in its own words).
- CreatePost is Rust's for a post of words, files and display blocks (post_display.rs: headings, stats, meters,
  rings, tables, lists, timelines, code, diffs, images, empties and stacks, each taking only the fields Python's
  check reads), with its decision, needs, expect, waiting_on, tasks and links (post_extras.rs). Charts, custom,
  spawn, form, tabs and other interactive blocks, a block id, a repeated or `_n` name, a question or two decisions, a
  block Python would refuse (a stat of 2 rows, a heading level past 3, nesting past 8, about 50 KB of blocks), a
  `request_id`, a node's or an extension's post, words that may be a command, a post past its limits, and words
  `text_refs::python_only` refuses (an
  `extension/` address, a non-ASCII digit, a number past 64 bits, `İ`/`ı`/`ſ`) go to Python before any write. So does
  a reply that would settle a decision whose settling runs Python (a secret, an MCP server, a permission, a workflow,
  or one a workflow run waits on), checked again under the writer lock: one that came between is rolled back and
  handed over (`hand_over`). Its wakes, Needs you, stream events and search rows come from the tables' triggers.
- UpdatePost and BlockService's CreateBlock, UpdateBlock, DeleteBlock and MoveBlock are Rust's for the author's own
  post of words, files, stacks and the display blocks CreatePost takes: its rows read under the writer lock, edited
  as protobuf JSON, checked by post_display.rs and saved as board.edit saves them (words, edited time, mentions,
  references, the `post.edit` audit row, files attached afresh, a block given with its id keeping its row). A post with
  a chart (a redraw isn't an edit), an Ask or another drawn block, or tabs or custom blocks; someone else's post; a
  node's call; and every refusal of the change (a block that isn't there, the post's last block, a block moved into
  itself, an id that isn't the post's) go to Python, handed over from under the lock when only the edit shows it.
- AnswerDecision and SettleDecision are Rust's for a plain decision, read under the writer lock: the answer posted as
  its reply as CreatePost writes one (meta `answer`), the decision's record and its `decision.answer` or
  `decision.settle` audit row (with the token). A decision for a secret, an MCP server, a permission or a workflow, or
  one a workflow run waits on (its settling runs Python's `on_decided`); a node's call; words with line breaks only
  Python's `splitlines` reads; and every refusal (not a decision, decided already, not theirs, no such option, no
  words) go to Python, handed over from under the lock.
- CreateJob reads which machines run an extension as Python's `ext_commands.states` does: every node's heartbeat in
  the last two minutes, then each machine's newest `node_streams` row while its heartbeat is fresh. The kinds core
  takes beside extensions' commands are `request_kinds.json`, compiled in: a build of the crate needs
  `src/messageboard/server/request_kinds.json` beside it. A params schema's `pattern` is matched as ECMA-262 does,
  Python's as `re.search`: the differences known (`$` before a final newline, `\d`, `\w` and `\s` past ASCII) have Rust
  refuse what Python takes, and such a value's refusal goes to Python, as Rust can't word it. Rust taking what Python
  refuses would queue a job Python wouldn't have. A new job's params are stored with their keys in another order than
  Python's, whose own order changes from run to run (protobuf's Struct map): the same JSON, other text.
- A member is online when they used the board in the last 10 minutes (members.last_seen, board.LIVE_SECONDS). Python
  also counts an app on its stream (streams.apps, in its memory), so the stream touches its person's last_seen when it
  opens and every 5 minutes while it's open (stream.py SEEN_SECONDS): Rust reads the same from the table. A member's
  `lastSeenAt` moves while their app is open, in both cores' answers.
- A device counts as in, for a join or leave it signs, from its own sign-in until it's taken out (no `left_at`), or
  while it's a root pinned on the workspace's machines: never "has joined". Both cores read it so (devices.py
  `is_in`).
- A node's stream counts for an extension card's state only while its heartbeat is fresh (120 s), and its machine's
  newest `node_streams` row is read. A node on the stream beats every 30 s, so this lags Python only when a stream
  stops beating.
- Today's extension sections and its Nodes ring read a node on the stream the same way: while its heartbeat is fresh,
  its `node_streams` row (with the `kinds` it takes, so a node without `pane.open` shows no section).
- Today's day comes from jiff's own copy of the tz database (jiff-tzdb, built into the binary); Python's from the
  machine's zoneinfo or the `tzdata` package. When the two copies are of different IANA releases, a zone whose rules
  changed between them can start its day at another moment. A zone jiff's copy hasn't got, or has under another case
  (`europe/london`), goes to Python's core, so a zone that isn't one is Python's 422 on both.
- Node health's `latest` is each extension's newest approved release in `extension_releases`, by version then by when
  it came. Python's catalogue also leaves out the names of services core runs (`ctx.registry`; none today: github is a
  node half) and skips a release whose manifest its checks refuse, for the next older one; Rust counts every release.
- An extension card reads `[extension]`'s name and version and which tables a manifest has. A release whose manifest
  Python's checks refuse (and leave out of the catalogue) still gets a card here.
- Rust reads its settings under `MB_` only, APNs' aside (`MB_SECRET`, `MB_DATA`, `MB_PYTHON_URL`, `MB_STORAGE`, `MB_EXTENSIONS`,
  `MB_OWNER`, `MB_DOCS_REPO`); Python reads `POINTMAN_` and `DAILIES_` names too. It never makes the signing secret: without
  `MB_SECRET` or `$MB_DATA/secret` it refuses to start.

- MeService: UpdateAvatar (Pillow's resize and WebP) and GenerateAvatar (OpenAI) are Python's alone. UpdateMe hands
  Python a new handle (board.rename rewrites old posts' mentions and may queue a rename_agent job), changes naming
  workspaces or an app, and an update mask that isn't a string or has `_` or a character past ASCII. CreatePushToken's
  `enabled` reads the APNs key file at each call (push.py reads it at start) under push.py's three prefixes, so board-rs
  needs the same APNS settings and key file as the board. CreatePairing's link names the host as the request's
  headers give it (X-Forwarded-Proto, X-Forwarded-Host, Host); with no Host it goes to Python.
- GetLaunch (launch.rs) runs each part whose call is in `CALLS` here, with launch.py's request, and asks Python's core
  for the rest as one GetLaunch with `only` those parts (its token, `since` and `tz`), merged in with its `errors`;
  Python out of reach names them in `errors`. A part moves to Rust when its call joins `CALLS`. A request handed to
  Python keeps the client's Host, which Python names itself by (an extension card's hook URL).
  A launch the board signed (X-MB-As) asking for any part not in `CALLS` is handed back whole before any part runs.
- A request that doesn't parse gets Python's status and code, in buffa's words rather than protobuf-python's.
- Every number in a JSON body must be within ±2^53, checked before the sign-in, in numbers.py's words. A JSON body
  serde can't read (NaN, Infinity, 1e400 among them) goes to Python, as does one with a run of 19 or more digits:
  Python keeps a whole number's digits where Rust reads a float.
- A theme that isn't TOML gets the same line, in toml_edit's words rather than tomllib's.
- A settings change's keys are kept in the order sent; Python's come out of a protobuf map in its own order.
- A time Python writes from a float (a run event's `at`, a Linked post's `createdAt`) can carry float noise in its
  nanoseconds (`.798000128Z`), where Rust writes the milliseconds (`.798Z`): the same instant.
- Each core keeps its own rate limits, so a call Rust answers gets its own bucket beside Python's.
- An app's or node's /v1 call over the stream follows rust-calls too (`typed/rust.py` `relay`, MB-1027): it goes to
  the Rust core as Caddy would send it over HTTPS, with its own token and no X-MB-As, and the stream's log line names
  the core that answered. MCP tools and slash commands run Python's code, beside the forward above, until the tool
  server moves.
