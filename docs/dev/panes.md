# Panes: one kind, fed by a node

James, thread 4815 ([4816]–[4824]): the apps' panes shouldn't embed applications one by one. A pane shows
something that lives elsewhere, and everything an extension shows comes from a node. The apps register
no extensions, so every extension works on the Mac, the iPhone and the iPad alike, and nothing the apps
run is downloaded (App Store rule 2.5.2).

This is the protocol between a node (an extension, or the node itself), core and the apps. It
generalises terminals ([terminals.md](terminals.md)), which already work this way.

The draft for review, with the flow, blocks, a board and layouts to click through, is the Spacesheep
space https://spacesheep.dev/@james/pointman-pane-protocol (James, 4815 [4825]). This file is the
spec; keep the two in step.

## The rule

- **A pane shows something that lives elsewhere.** What it shows lives on a node: an extension's
  data, a shell, an agent's session. The pane only attaches, and the app can quit, move to another
  device, or come back later.
- **One kind of pane, six formats.** The node picks the format of each pane. The apps carry one
  renderer for each format, and nothing per extension.

  | Format | What it is | For |
  |---|---|---|
  | `blocks` | A tree of native blocks (below), updated by edits | Most panes: GitHub's diffs and conversation, rota's accounts, CI |
| `board` | Items in core's projects shape ([projects.md](projects.md)), drawn by the native board | Linear, GitHub Projects and Jira boards (James, 4815 [4826]) |
  | `terminal` | The encrypted byte stream terminals already use | Neovim, shells, agents' sessions |
  | `page` | HTML the node serves, in a sandboxed web view | What blocks can't do yet: a Spacesheep page, a Blender preview |
  | `video` | Live frames, sealed, on a direct path only ([video.md](video.md)) | A camera, a screen, a render's viewport |
  | `call` | Sound both ways, sealed, on a direct path only ([call.md](call.md)) | A voice call with agents |

- **What stays native, outside panes:**
  - the thread and the board, which are core's own data, not a node's;
  - signing, secrets and devices (Face ID, device keys, vault sheets), which have to be the app's own
    and never something a node draws.
- **Work you do *in* a tool stays in the tool.** Neovim runs in a `terminal` pane and talks to
  Pointman through a plugin on the node's socket. Blender and Resolve stay their own apps, and Pointman
  hands them context. Nothing is rebuilt inside the apps.

## Opening a pane

1. **What asks.** Someone taps something an extension claims (a link its manifest's `[[links]]`
   matches, a `/command`, an item, a button), or restores a saved layout. The app sends:

   ```json
   POST /v1/workspaces/{ws}/panes
   {"extension": "linear", "machine": "mac-m4", "open": "board", "target": {"project": "ALA"},
    "context": {"thread": "thr_4159", "item": "item_326"}}
   → 201 {"id": "pane_12", "extension": "linear", "machine": "mac-m4", "state": "opening",
          "snapshot": {"format": "board", "title": "ALA", "as_of": "…", "board": {…}}}
   ```

   - `open` names one of the extension's `[[panes]]` (below).
   - `machine` is optional: core picks a machine where the extension runs, preferring the asker's own.
   - `context` is what the person is looking at (see Context below).
   - A `video` or `call` pane's open also brings `sealed_key`, `open_id` and `signed`, and names its `machine`
     ([video.md](video.md), [call.md](call.md)): core refuses it without the key (422) or a device's signature that checks
     (403), and any other pane with them (422). Its format comes from the manifest in core's catalogue;
     a pane core doesn't know is a video or call one when its open brings a key, and its `opened` says which.

   **It opens at once** (James, 5179 [5199]: pane management stays smooth and fast): `snapshot` is
   what this view last showed the person, so the app draws it straight away and the node's `set`
   replaces it. With no node running the extension, the answer is `state: "away"` with the snapshot and
   no id (409 when there's no snapshot either).

   The other routes: `GET …/panes` (yours open now), `GET …/panes/{id}` (one, with its snapshot),
   `DELETE …/panes/{id}` (close it, as `pane_ctl close` does).

   **A pane on every node** (EXT-65; James, thread 17979 [18763]: live traces show every machine's activity). A
   pane its manifest declares `machines = "all"`, opened with no `machine`, opens on every machine whose node runs
   the extension now. The answer is the first one's, as above, plus `group`: every member, the first too, each
   `{id, machine, state, format, title, snapshot}` (the whole PaneOut). Those opening come first, by machine name.
   Then each machine whose node is away, but last reported the extension (node health), joins as `away` with its
   snapshot and no id, if it has one. An app that doesn't know `group` shows the first.

   ```json
   POST /v1/workspaces/{ws}/panes  {"extension": "trace", "open": "live", "target": {}}
   → 201 {"id": "pane_40", "machine": "air", "state": "opening", …,
          "group": [{"id": "pane_40", "machine": "air", "state": "opening", …},
                    {"id": "pane_41", "machine": "studio", "state": "opening", …},
                    {"id": null, "machine": "nixos", "state": "away", "snapshot": {…}}]}
   ```

   - Each member is an ordinary pane: its own frames, inputs, close and claim. The apps draw the group as one
     view.
   - It opens whole or not at all: every member counts against the 32 open at once.
   - **Closing the first closes the group** (loupe, 17979 [18911]: today's apps know only the first). Each
     member after the first records it as `group_of`. Its person closing the first closes every member still
     open, each told to its node and the apps as one close is. That's a DELETE, the app's `pane_ctl close`, or
     an app's `panes_held` leaving it out, even once the first has closed already. A member closed alone closes
     only itself, and the first's node going away closes nothing else: the apps go on showing the other
     machines (waterfall, [18915]). An app closing a member core has closed already changes nothing (DELETE: 204).
   - Naming a `machine` opens just that one, with `group: null`, as does any pane not declared `all`.
   - With no node on the stream: the away members alone (409 when none has a snapshot).
   - Each machine's snapshot is its own: an `all` pane's key has the machine in it (Kept when the node is away).

2. **Core** checks that the person may use that extension, records the pane (the `panes` table), and
   queues `pane.open` to that machine's node: `{pane, extension, open, target, context, viewer: {person,
   device}}`. Who may open a pane is anyone in the workspace who may use the extension. A pane is its
   opener's. Sharing a pane is a later step.

3. **The node** hands it to the extension (JSON-RPC `pane.open`, below), which answers with its format,
   title and first content. The node sends `pane_ctl opened`, then the content.

4. **Frames** go both ways through core by id, as terminals' do, until either side closes the pane.

`terminal` panes open as terminals do (`POST …/terminals`, sealed key, signed by a device). They only
show in a layout as panes, and nothing about them changes.

**A command's answer opens one** (EXT-16; `/review` opens the review pane, [review.md](review.md#opening-one)). An
extension's `/command` can answer `{text, blocks, pane: {open, target}}`. `open` names one of its own `[[panes]]`
whose `opens` has `command`; `target` is an object of at most 4 KiB. Core puts the post up as usual. Then it adds
that pane to the layout of whoever ran the command, beside the post's thread, on the device whose app ran it, its
node the machine that answered. A pane declared `machines = "all"` names no machine there, so it opens as a group
(EXT-65). The app opens it as any pane in its layout. A command declared `machines = "any"` (`/trace live`) runs on
the first machine online by name when none is named, rather than asking which ([extensions.md](extensions.md#fields)). The post's `extension.pane` says
`{open, at}` (its address on that device). A pane it can't open goes in the post's `extension.problems`: one that
isn't its extension's, one no command opens, or a command run where no device's app asked (an agent's, the CLI's).
A button's tap works the same, on the tapper's device.

## Frames

On the stream ([stream.md](stream.md)), as stream.proto's `PaneFrame` and `PaneCtlFrame` in protobuf's standard JSON
(protocol 2). `blocks` and `board` panes use them; terminals keep their own `term` frames. Core relays them by id,
from the node to the opener's apps and back, exactly like `term` frames. Each frame kind has its cases, both ways, in
`proto/fixtures/stream/pane.json` and `pane_ctl.json`.

```json
{"pane": {"id": {"value": "pane_12"}, "seq": "3", "set": {"blocks": [{"name": "h", "text": {"markdown": "PR 42"}}]}}}   // node → app
{"pane": {"id": {"value": "pane_12"}, "seq": "4", "edit": {"edits": [{"replace": {"block": {"name": "h", "text": {"markdown": "PR 42 · merged"}}}}]}}}
{"pane": {"id": {"value": "pane_12"}, "seq": "5", "input": {"kind": "tap", "fields": {"block": "approve", "value": null}}}}   // app → node
{"pane": {"id": {"value": "pane_12"}, "seq": "6", "refused": {"input": "5", "reason": "Linear decides when parents close"}}}  // node → app
{"pane": {"id": {"value": "pane_12"}, "seq": "7", "message": {"data": {"type": "add", "elements": []}}}}  // node → app, a page's
{"paneCtl": {"id": {"value": "pane_12"}, "opened": {"format": "PANE_FORMAT_BLOCKS", "title": "PR 42 · Fix the keeper"}}}
{"paneCtl": {"id": {"value": "pane_12"}, "context": {"context": {"thread": {"value": "thr_4159"}}}}}  // app → node
{"paneCtl": {"id": {"value": "pane_12"}, "close": {"reason": "closed"}}}
```

The rest of this file writes a frame as the relays check it, `{"t": "pane", "op": "set", …}`: typed/stream.py's
`frame_dict` and `frame_pb` turn one into the other.

- **`seq`:** each side counts its own from 0. A receiver drops a frame whose `seq` isn't higher than the
  last it took. Core renumbers app → node inputs per pane, so two apps on one pane (the Mac and the
  iPad) make one count for the node; `refused.input` is that number (loupe, 5179 [5250]).
- **`set`:** the whole content, panes.proto's `PaneContent`: `blocks`, blocks.proto's blocks, or `board`, an object.
  **`edit`:** panes.proto's `PaneEdit`s, applied in order, all or none: a block by its `name` (insert, replace,
  remove, move), or a block's items by their ids ([Extensions' edits](#extensions-edits-types-9)). Core passes an
  edit it can't apply to its snapshot on, and keeps no snapshot until the next `set`. Protocol 1's `patch` (RFC 6902)
  is gone: PaneFrame's field 4 is reserved.
- **Size:** at most 1 MiB a frame, which is the stream's limit. A bigger `set` is refused, and a pane
  that needs more uses a `page`.
- **Numbers:** finite and within ±2^53, as everything on the stream. `seq`, `req` and `part` are whole
  numbers from 0 to 2^53, and an image (a `files` block's file) is 1 to 4096 px wide and high. Core drops a frame
  that breaks one, a `set` or an `edit`.
- **`message`** (EXT-220): data for a `page` pane's page, any JSON, node → app only. Core passes it to the pane's apps
  as it passes `set`, keeps nothing of it, and drops one from an app or for a pane that isn't a page. The app hands
  each to the page as `window.dispatchEvent(new CustomEvent("pointman", {detail: data}))`; ones that come while the
  page loads wait, in order (at most 64, the oldest going), and go once it has. The page's way back is unchanged:
  `postMessage` → `input`.
- **Esc in a page** (EXT-284, the Mac app): Esc leaves the page for the app. A page with a step back of its own says so
  with `window.postMessage({kind: "esc", on: true})`: Esc then goes to the page, until it says `on: false` or loads
  another document. Esc with ⌘, ⌃ or ⌥ still leaves it. The app keeps this post: it's not an `input`, and an app that
  doesn't know it drops it.
- **`refused`:** the input with that `seq` didn't apply, and why. The app undoes what it showed early
  (a card snaps back) and shows the reason. An input that worked needs no answer: its edit is the
  answer.
- **`resend`** (`pane_ctl`, app → node): send the whole content again, as a `set`. An app sends it when
  an edit doesn't apply on its side, rather than reopening the pane (loupe, 5179 [5231]).
- **`panes_held`** (app → core, `{"panesHeld": {"ids": [{"value": "pane_159"}, …]}}`): the panes the app shows now,
  sent once per stream connection when no open is under way, an empty list if none (loupe, 5179 [6170]).
  Core closes the panes that app's token opened that aren't listed, reason `app let go`, except any opened in
  the last 5 s. That clears panes a force-quit or a lost open answer left behind, which the 30 s
  "apps gone" rule misses when the app is back in time.
- **A board's inputs:** `{kind: "move", item, to: <state name>}`, `{kind: "rank", item, before | after:
  <item id>}`, `{kind: "open", item}`, `{kind: "edit", item, fields: {…}}`, `{kind: "create", fields: {…}}`,
  `{kind: "comment", item, body}`.
- **`input` events:** `tap` (a button or a row), `submit` (a form's values), `select` (a list or tabs),
  `scroll_end` (load more), `resize` (`cols`/`rows` or `width`/`height`). Each names the block that
  sent it.
- **Control ops:**

  | `op` | From | Carries | What |
  |---|---|---|---|
  | `opened` | node | `format`, `title`; a page's `path` (its file, under the pane); a video pane's `video`, a call pane's `call`, and either's `direct` | It's open; content follows |
  | `title` | node | `title` | The title changed |
  | `context` | app | `context` | What the person is looking at changed (below) |
  | `resend` | app | | The whole content again, as a `set` |
  | `close` | either side, or core | `reason` | Close it |
  | `closed` | node, or core to apps | `reason`; a video or call pane's `bytes_down` and a call pane's `bytes_up` (recorded, not passed on) | It's closed |
  | `direct` | node | `on` and/or `direct`, as a terminal's | A video or call pane's path attached or gone, or where the node is now |
  | `resume` | node, no `id` | `panes: [{id, extension, open, target, person, up}]` | The panes it still has open, straight after its hello (below) |

- **Core closes a pane** for the same reasons as a terminal: idle 30 minutes, the node gone (its stream
  dropped) and not back for it within 60 s, the app gone for 30 s, 24 hours old, or no node took it in
  60 s. A `blocks` pane that closes because its node left keeps its last content (below). A video or call
  pane with a path attached (`direct` `on`) is never idle, and its `pane` frames are dropped both ways: they go
  on its direct paths only.
- **A node that comes back keeps its panes** (James, thread 6216). When a node's stream drops, or core
  restarts, its panes wait 60 s: core's `welcome` says so as `pane_resume: 60`, and a node holds its panes
  only for a core that says it. Core tells the apps nothing meanwhile and drops their frames for those
  panes, except a `close`. A node that reconnects sends `pane_ctl {op: "resume", panes: [...]}` straight
  after its hello, an empty list if it has none. It names each pane it still has open: its `id`,
  `extension`, `open`, `target`, the `person` it's for, and `up`, the last input `seq` it had (core numbers
  on from there).
  - Each one core holds for that machine, as the same extension's pane with the same target and person,
    is the node's again. Core sends it `resend` so the apps get its content afresh. The node keeps counting
    its own `seq` from where it was: the apps drop a frame whose `seq` isn't above the last they had.
  - Any other gets `close` back, reason `not held`.
  - The machine's waiting panes the node didn't name close then, and so do all of them if it doesn't send
    `resume` within 5 s of its hello. Nobody back within 60 s: they close as `node_gone` (`core
    restarted` after a restart), with `as_of` for their apps, as before.
- **A frame for a pane core doesn't hold** (it closed while the app was away and the `closed` was
  lost, core restarted, or it was never this person's) gets `closed {reason: "gone"}` back, the same
  answer in every case. An app still showing that pane reopens it (`POST …/panes` again), so a pane
  never sits frozen after a reconnect: on coming back, an app sends `resend` for each pane it shows.

## Blocks, version 2

Version 1 (`text`, `chart`, `actions`; [extensions.md](extensions.md#slash-commands-and-blocks)) stays
as it is for extensions' answers. Panes use version 2, a superset. Every block has `type` and an `id`
that's unique in the pane; containers have `children`.

**In posts** (James, thread 649 [16405]: "more dynamic and visual rather than always walls of text"): a post can
carry version 2's display blocks under its text, `stack`, `heading`, `text`, `stat`, `meter`, `ring`, `table`,
`list`, `chart`, `code`, `diff`, `image`, `timeline` and `empty`: `NewPost.blocks` (and `NewThread`'s), MCP
`create_post(blocks=[…])`, `pointman post --blocks FILE`, and an extension's `board.post` ([extensions.md](extensions.md)). Nothing that takes input: no `tabs`, `checklist`, `form`,
`credential` or `actions`, and no `tap`, `more` or `swipe`, since no extension answers a post (a choice is a
decision: an Ask block with a choice). Core checks them whole (core's `post_blocks.py`, the fields as the apps read them, ids unique
in the post, a chart's spec as `charts.validate_spec` takes it, an image an `asset_<id>` of the post's workspace or an https link, at most
64 KB as JSON) and refuses the post saying where and why (`blocks[1].value: must be text or a number`). They're kept
as the post's block rows after its words (types.md, TYPES-13). The text stays required: it's what
notifications, search, previews and agents read. get_thread and get_post show a text block as its words, any
other as its family and compact JSON (typed/text.py).

| Block | Fields | Drawn as |
|---|---|---|
| `stack` | `children`, `axis` (`v` or `h`), `gap` | A column or a row |
| `tabs` | `tabs: [{id, title, children}]`, `selected` | Tabs. A change sends `select` |
| `text` | `markdown` | Text, as a post's |
| `heading` | `text`, `level` (1–3), `subtitle` | A title |
| `stat` | `label`, `value`, `delta`, `tone` | A tile |
| `meter` | `label`, `value`, `max`, `tone`, `note` | A bar, such as an account's 5 hours |
| `table` | `columns`, `rows` (each with an `id`), `tap` (bool) | A table. A tapped row sends `tap` |
| `list` | `items: [{id, title, subtitle, badge, icon, tone, link, avatar, at, context, note, swipe}]`, `tap`, `more` (bool), `limit`, `style` (`rows`, `cards`, `lines`) | Rows in a box (`rows`), each a card as Today's Waiting on you (`cards`), or a line each as its Done today (`lines`). A row opens its `link`, else sends `tap`; `swipe: [{id, title, tone}]` (at most 2) sends `swipe {item, action}`; `limit` shows that many, then "Show all N"; `more` sends `scroll_end` ([today.md](today.md#blocks-added-panesmd-blocks-version-2)) |
| `ring` | `value`, `of`, `fill` (0–1), `tone`, `title`, `detail`, `link` | A number in a ring, as Today's; a `stack` (h) of them is Today's row of rings. A tap opens `link` |
| `checklist` | `items: [{id, text, done, link}]`, `add: {placeholder}` or null, `reorder` (bool) | Rows with a tick, as Today's todos. Sends `check`, `uncheck`, `add`, `edit`, `move` and `delete` ([today.md](today.md#inputs)) |
| `chart` | `spec` (chart/v1) | As in posts |
| `code` | `text`, `language`, `path`, `lines: [from, to]`, `start` (first line's number) | Highlighted code, scrolled to `lines` |
| `diff` | `files: [{path, previous_path, status, additions, deletions, patch}]`, `lines` | Unified diffs, one file after another (GitHub's `patch` as it is) |
| `image` | `file` (`asset_…`, or a URL core can fetch), `alt`, `width` | An image |
| `timeline` | `events: [{id, at, who, kind, markdown}]` | A conversation: comments, reviews, CI |
| `actions` | `buttons: [{id, title, tone, confirm}]`, at most 6 | Buttons. A tap sends `tap` |
| `form` | `fields: [{id, kind (text, secret-ref, select, toggle, number), label, value, choices}]`, `submit` | A form. Submit sends `submit` with the values. A secret is never a field: `secret-ref` names a vault item for the app's own sheet |
| `credential` | `form` (one of the extension's `[[credentials]]`), `title`, `label` | The extension's credentials form, opened in place in the pane: Sign in where the form can (MB-216), or paste a value, sealed on the device as `/rota add` is. Once it's in the vault the pane gets `tap` with the block's id and `"added"`. No secret ever passes through the pane |
| `empty` | `title`, `note` | A placeholder: nothing here yet, or what went wrong |
| `review` | `review`, `rev`, `files_rev`, `machine`, `folder`, `thread`, `title`, `source`, `uncommitted`, `files` (as `diff`'s), `threads: [{id, path, side, line, end, state, outdated, events}]`, `rounds: [{id, n, title, answers, files, state, reason}]`, `waiting`, `outbox` | A review of a diff: comments as conversations on its lines, and agents' rounds to accept or reject ([review.md](review.md#the-review-block), EXT-15). A pane's only, never a post's. Its inputs and keys are review.md's. An app posts an `outbox` only under a key it made itself |
| `waterfall` | `title`, `state` (`live`, `done`), `started`, `compact` (bool), `thread`, `totals`, `spans: [{id, parent, kind, name, detail, agent, model, service, start_ms, end_ms, cost_usd, tokens_in, tokens_out, tokens_cached, state, input, output}]` | Agents' work as timed bars: a tree of agents, their runs, and the runs' model and tool calls, growing while it's live ([below](#the-waterfall-block), EXT-54). A pane's only, never a post's |
| `traces` | `days`, `more`, `loading`, `items: [{id, thread, title, state, start, end, agents, machines, totals}]` | A row per thread agents worked in over the last `days`, for the trace navigator to search and filter ([below](#the-traces-block), EXT-70). A pane's only, never a post's. Not checked by the node yet |

- **`tone`** (stat, meter, ring, list items and their swipes, actions' buttons) is one of five (loupe, 5179 [5288]): `good`
  (green: done or healthy), `warn` (orange: close to a limit), `bad` (red: needs you), `info` (blue: new
  or working) and `neutral` (grey, the default). The apps read a few synonyms (`ok`, `error`, `accent`)
  as the nearest of these, but extensions send these five.
- **A block the app doesn't know** is drawn as `empty` with its type. The node passes it through
  (with an `id` and a `type`, ids unique, inside the size limit), so an extension can use a new block
  before every node updates. A block that doesn't check is
  left out, and the pane's `problems` say why, so its author sees it.
- **The vocabulary grows rarely, through loupe,** and every extension shares each addition. A new
  block is a change to the apps, never to an extension.

### The waterfall block

Agents' work as a live trace (James, #extensions "agent-visualizers", 17979 [17980]; the shape is loupe's, [18057]; EXT-49,
EXT-52 to 54). It's a tree of agents, their runs, and each run's model and tool calls, drawn as timed bars. The trace
extension sends it in its `trace` pane, opened with `/trace` or an agent's `open_pane`. It's a pane's only: a post that
has one is refused. Core's own `trace` and `traces` panes ([layouts](#layouts), MB-1007) draw GetTrace and ListTraces
instead, with no extension: `open_pane(trace="ch_N")`, `open_pane(list="traces")`, and `/trace` once Trace is gone.

```json
{"type": "waterfall", "id": "tr", "title": "Security check, 22 Oct", "state": "live", "started": "2026-10-22T02:18:00Z",
 "totals": {"ms": 4512000, "cost_usd": 69.41, "tokens": 2460000, "tokens_cached": 216000000, "llm_calls": 514,
            "tool_calls": 590, "errors": 15},
 "spans": [{"id": "a:pm-cli", "parent": null, "kind": "agent", "name": "@pm-cli", "agent": "pm-cli",
            "model": "claude-opus-5-5", "start_ms": 108724, "end_ms": null, "cost_usd": 7.11, "state": "running"},
           {"id": "r:5220", "parent": "a:pm-cli", "kind": "run", "name": "Run 5220", "agent": "pm-cli",
            "start_ms": 108730, "end_ms": null, "state": "running"},
           {"id": "l:1", "parent": "r:5220", "kind": "llm", "name": "Model call", "detail": "Bash, Read",
            "agent": "pm-cli", "model": "claude-opus-5-5", "start_ms": 109566, "end_ms": 114908, "cost_usd": null,
            "tokens_in": 1407, "tokens_out": 7, "tokens_cached": 649347, "state": "ok"}]}
```

| Field | What it is |
|---|---|
| `state` | `live` while the trace grows, `done` once it's finished |
| `started` | When it starts, as an ISO time. Every `start_ms` and `end_ms` counts ms from it |
| `totals` | `ms`, `cost_usd`, `tokens`, `tokens_cached`, `llm_calls`, `tool_calls`, `errors`: the stat tiles |
| `compact` | True in the Live pane (EXT-55): no stat tiles, a one-line header (title · agents · duration · cost · Live or "ended 12 min ago"), folded to agents |
| `thread` | The thread it's the trace of. ↩ on a compact block's header runs `/trace thread <thread>`, which opens the full trace (patchbay, [18125]) |
| A span's `kind` | `agent`, `run`, `llm` (a model call), `tool`, or `task` (a sub-agent) |
| `name`, `detail` | What it is. A model call is named "Model call", with the tools it asked for as its `detail` ("Bash, Read"), so the apps can group repeats |
| `agent`, `model` or `service` | Whose span it is, and its model or service, for its icon |
| `end_ms` | Null while it runs |
| `cost_usd` | Null when it isn't known |
| `tokens_in`, `tokens_out`, `tokens_cached` | A model call's tokens |
| A span's `state` | `running`, `ok` or `error` |
| `input`, `output` | At most 300 characters each, and only once asked for (below) |

- **Spans only append,** sorted by start, each after its parent, so a span's index never changes. The edits are
  `putItems` on the block's spans (a new span, then the same span again with its `end_ms`, `state` and `cost_usd`),
  and `replace` with `keepItems` for its `totals` and `state`.
- **The Live pane** (`/trace live`, EXT-55) is a list of compact waterfalls: running ones first, then those that
  finished in the last 2 h. The extension adds a block when a trace starts, replaces its `state` when it ends, and
  removes the block after 2 h. A [`traces` block](#the-traces-block) follows them, listing the last 7 days.
- **Input and output come when asked for.** A `set` carries none, which keeps a trace inside a pane's 1 MiB. ↩ on a
  span sends `{kind: "open", block, span}`, and the extension puts that span again with its `input` and `output`.
- **What the node checks** (node/src/extensions/panes.rs), on a `set` and on the result of every edit:
  - a `title`, and a `state` of `live` or `done`; `compact` true or false, and `thread` a thread's id, when given;
  - `totals`' numbers aren't below 0;
  - at most 10,000 spans, each with an `id` unique among them;
  - each span's `parent` is null or a span before it;
  - each span's `kind` and `state` are one of theirs, and it has a `name`;
  - `start_ms` is a number, 0 or more; `end_ms`, costs and tokens are null or a number, 0 or more;
  - `input` and `output` are at most 300 characters.

  An edit that breaks any of these is dropped whole, as any pane's is. The node doesn't check that spans are in start
  order, or that a span ends after it starts. A live trace can break either, and a refused append would put every
  later span's index out by one. So the apps draw by `start_ms`, and clamp a bar that ends before it starts.

### The traces block

The trace navigator's list (James, 17979 [19168]: "most recent + live traces by default", searchable and filterable;
the shape is patchbay's, [19179], agreed by loupe, [19180]; EXT-70). Trace 0.2.0 sends it in the `live` pane, after the
compact waterfalls. It has a row per thread that agents worked in on that machine over the last `days`. A `live`
pane opens on every machine running Trace, so each member sends its own.

```json
{"type": "traces", "id": "recent", "days": 7, "more": true, "loading": false,
 "items": [{"id": "17979", "thread": 17979, "title": "agent-visualizers", "state": "live",
            "start": "2026-10-23T01:12:00Z", "end": null, "agents": ["loupe", "patchbay"], "machines": ["mac-m4"],
            "totals": {"ms": 79295386, "cost_usd": 160.09, "tokens": 5270532, "tokens_cached": 560382139,
                       "llm_calls": 1204, "tool_calls": 1238, "errors": 16}}]}
```

| Field | What it is |
|---|---|
| `days` | How far back it lists |
| `more` | True when this machine has older rows than it's sent |
| `loading` | True while the machine first reads its week of run logs. It's a few seconds, then the rows come |
| An item's `state` | `live` while an agent works in the thread, else `done` |
| `start`, `end` | Its first and last agent activity, as ISO times. `end` is null while it's `live` |
| `agents` | Every agent that worked in it, the first to start first |
| `machines` | The machine the row is from. Merged rows join theirs |
| `totals` | A waterfall's `totals` for the thread, summed over every run in it |

- **Order:** running rows first, newest started first. Then the rest, newest last activity first.
- **At most 200** at first, every running one included. The input `{kind: "more", block: "recent", before}` adds up to
  200 more, finished before `before` (an ISO time; without one, before the oldest row sent). A row list grows to
  1,000 at most.
- **Updates** are `replace` ops of `/b/recent/items`, `/b/recent/more` and `/b/recent/loading`. They come at once
  when a row comes, goes, moves or changes state. A change to numbers alone waits up to 10 s.
- **Merging a group:** join rows on `thread`, take the earliest `start` and the latest `end` (null if any member's
  is live), join `agents` and `machines`, and add up `totals`. `more` goes to every member, each with the merged
  list's oldest `end`. A live row's playhead comes from the compact waterfall with the same `thread`.
- **What the node checks:** nothing of its fields yet. It passes the block through, like any it doesn't know.

## Boards

James, 4815 [4826]: a tracker's extension is a translation layer from its structure into ours, and
our own boards stay native in core. So a `board` pane carries what core's items carry, and the apps
draw it with the same board view they use for core's projects: the same columns, cards, filters and
drag. A Linear team's board and the MB board look and behave alike.

```json
{"t": "pane", "id": "pane_14", "seq": 0, "op": "set", "board": {
  "project": {"key": "ALA", "title": "Spark", "leading_tool": "linear"},
  "states": [{"name": "In QA", "category": "review"}, …],
  "items": [{"id": "lin_9f2", "ref": "ALA-1893", "level": "task", "kind": "bug", "title": "…",
             "state": "In QA", "category": "review", "owner": "james", "parent": "ALA-1767",
             "sprint": "Sprint 41", "target": "2026-10-10", "priority": "high", "rank": "a0V",
             "url": "https://linear.app/…/ALA-1893"}],
  "groups": {"sprints": […], "milestones": […]}}}
```

- **Fields** are projects.md's names and meanings: `state` is the tool's own name, `category` one
  of the seven, and owners are mapped to members where `identities` knows them. The translation is
  the extension's `tracker.toml`, the same map the mirrors use (projects.md, section 5).
- **Patches** address items by id: `/i/<id>/state`.
- **Inputs** are the board's own gestures: `move {item, to}`, `rank {item, before | after}`,
  `open {item}`, `edit {item, fields}`, `create {fields}`, `comment {item, body}`. The extension makes the change in its tool and sends the patch
  back, so the card settles where the tool put it. A refused move snaps back with the tool's reason.
- **A pane or a mirror.** A `board` pane is a live view: nothing is stored in core but its snapshot.
  A mirror (projects.md, section 6) copies the items into core, which agents need for `list_tasks`,
  evidence and moves. Use a pane to look at a team's board, and a mirror for a project the board's
  agents work on. Both use the same map, so moving from one to the other changes nothing on screen.

## Context

The person's focus (the thread open, the item selected, the agent in view) goes to every open pane as
`pane_ctl context`, and to `pane.open` (James, thread 4815: share context instead of embedding apps).
An extension decides what to do with it. When MB-286 is selected, GitHub's pane shows its PR and the
terminal pane moves to its agent's session. Context is ids (`thread`, `item`, `agent`, `post`, `file`), and a
place in a file (EXT-16): `path` (at most 1024 characters, no control characters), with `line` and `end` (1 to
10,000,000, `end` at least `line`). A line needs its path. Core refuses anything else with a 400, and passes the
rest on as it came.

**File links** carry the same place: `pointman://file?machine=mac-m4&path=%2FUsers%2Fjames%2Fx%2Fnode%2Fsrc%2Fgc.rs&line=503&end=505`.
The path is absolute and URL-encoded; `line` and `end` are optional. A review's send writes each item's place as
one ([review.md](review.md), `node/src/gc.rs:503`), and agents can too. The apps draw it as a file pill. A tap
sends that place as `context` to the panes open on that machine: Neovim's jumps there. If no pane takes it, the app
runs `/nvim open <path>:<line>` there (EXT-21), whose answer opens Neovim beside the thread.

## Layouts

A layout is data, kept in core for each of a person's devices, so a relaunch brings its panes back. It's
windows, each with tabs, each tab a tree of splits and panes (James, 5179 [5226]):

```json
GET/PUT /v1/workspaces/{ws}/layout
{"version": 3, "windows": [{"tab": 0, "tabs": [
  {"title": "Panes", "root": {"split": "h", "ratio": 0.6, "children": [
    {"pane": {"kind": "thread", "thread": "thr_4815"}},
    {"split": "v", "children": [
      {"pane": {"kind": "page", "url": "https://github.com/pointman-ai/pointman/pull/42", "thread": "thr_4815"}},
      {"pane": {"kind": "terminal", "terminal": {"kind": "session", "handle": "shipwright"}}}]}]}},
  {"title": "Spark", "root": {"pane": {"extension": "linear", "open": "board", "target": {"project": "ALA"}}}}]}]}
```

- **Addresses:** `w1:t2:p3` is window 1, tab 2, pane 3, panes counted in
  reading order (depth first, left to right, top to bottom). `t2:p3` is in the front window, `w2:p3` in
  window 2's front tab, `p3` in the front tab. The CLI (`--at t1:p2`), agents' tools and the apps use
  them.
- A layout names how to open each pane, never a pane's id. Opening one opens fresh panes, so a layout
  is safe to share, and an agent can arrange one for a task ("this thread, its PR, its agent's
  terminal"; [Agents drive panes](#agents-drive-panes)).
- Native kinds, core's own data drawn by the apps: `thread`, `project` (the Project pane: `{project: key}`, a native project or one an extension serves, MB-376; `{roadmap: true}`, every project's plan, the Roadmap, thread 2141 [16126]; neither while it's picking), `terminal`, `inbox` (`{list: inbox|needs_you|machines|usage|pinned|workflows|todos}`: the Inbox, Needs you, Machines, Telemetry, your pins (MB-624), your todos alone (MB-1252) or the workflows, their list and editor (FLOW-6), none for the Inbox; James, 5179 [12954]), `asset` (a file or artifact on the board) `page` (a docs or Spacesheep page by its https:// url, until the spacesheep extension serves pages as panes; loupe, 5179 [5264]), `traces` (the traces list: ListTraces, running first, then the last 7 days), `trace` (`{channel: "ch_N"}`: a channel's waterfall, GetTrace, live; both were the Trace extension's, MB-1007; [traces.md](traces.md)) and `extensions` (the apps' extensions manager: `{listing: "publisher/id"}` opens it on that extension's marketplace page, none on the list; thread 9921).
- `version` guards against two saves crossing (two devices that share, or a device and an agent): a 409
  carries the newer layout.
- **Each device keeps its own panes** (James, thread 7235 [7331]). Only the devices their person set to
  share use one layout between them, and by default none share:
  - A device is the one its app's token registered (`POST /v1/me/devices`, `devices.token_id`; the same
    key from a new token moves the device onto it). `GET`/`PUT …/layout` act on the caller's device's
    layout and say which: `device: {id, name, shares}`. A token with no device (the CLI, a node) reads
    and saves the shared one, with `device: null`.
  - `PUT /v1/me/devices/{id}` with `{"share_panes": true}` moves the device onto the shared layout, or
    makes its own the shared one when there's none yet. `false` gives it a copy of the shared one as its
    own. The device's own person only, audited, and its version never goes back. Settings › Panes ›
    "Share panes with my other devices" in the apps.
  - `layout.updated` reaches only the apps whose device uses that layout. Its `subject` in the event
    log is the device's id, or 0 for the shared layout.
  - Before this, each person had one layout. At the deploy it belongs to nobody (`unclaimed`), and each
    device still shows it until the first one reads it or saves to it. That device keeps it (in
    practice James's Mac). The others start empty and not sharing. Core can't tell which device saved
    it last: layouts kept no token.
- Limits: 8 windows, 20 tabs each, 64 panes in all, 8 splits deep, 64 KiB.
- On the iPhone and iPad, the windows' tabs show as one tab strip, and a tab as a stack: one pane at a
  time, the rest a swipe away. On the iPhone (and an iPad window too narrow for tiles) the panes are
  pages beside the app's tabs, with a strip of pills on top (the Board's first) and the tab bar at the
  bottom staying put: a swipe in from the right edge pages to the next pane, from the left edge to the
  one before, and to the Board from the first, the lit pill gliding along; a tab tapped goes back to
  the Board. Only the screen's edges, so swipes inside a pane stay its own, and the left edge is iOS's
  back swipe while a pane has a screen pushed (thread 7235).

## Agents drive panes

James, in review: agents can open, move, create and close panes, and they do by default. Other people
can't: a person's panes are theirs alone.

- **Whose panes.** An agent drives the panes of the person it's working for: whoever's post woke its
  run; else whoever mentioned it last in the past 6 hours (a resident session the channel pushes posts
  to has no run); else whoever spawned it; else its workspace's owner. So an agent always has someone's
  screen to show things on (James, thread 4815 [5541]), and only one person's at a time.
- **Which device.** Each device keeps its own panes, so the agent picks one (James, thread 7235 [7335]).
  `read_pane_layout` lists each of the person's devices, whether its app is open now, and its panes.
  Addresses start with a short name made from the device's name (`iphone:w1:t1:p2`: "James's
  iPhone" is `iphone`, "Pointman on this iPad" is `ipad`). `open_pane` takes `device=`, which it needs
  when the person has more than one; the error lists them. With one device it's that one. A person
  with no device yet has only the shared layout, and its addresses name none. A pane moves only
  within one device.
- **Its tools** (MCP, MB-344), which change the device's layout in core. Places are addresses
  (`iphone:w1:t2:p3`; `iphone:t2` a whole tab):

  | Tool | Does |
  |---|---|
  | `open_pane(extension, pane, target \| thread_id \| terminal_of \| project \| list \| page \| shell, device?, at?, split?, new_tab?)` | Opens one on `device`: an extension's pane, a thread, a terminal on an agent's session, a shell it types in (`{machine, folder, command?}`: `command` starts a program there, like `nvim .`), a project's board (its key), one of the app's lists (`list`: an inbox pane's, below; FLOW-6; `traces`: the traces list), a channel's trace (`trace`: ch_N), or a web page by its https:// link (the apps' own `page` pane, as a Spacesheep page an agent made; thread 6914). A page that's open already on that device (the same link, less its query, fragment and a trailing `/`) is that pane: its address, nothing saved (MB-1065). Beside `at` (a pane, or into a tab), else beside the thread the agent is working in, else in the front tab; `new_tab` puts it in a new tab. Answers its address and whether that device's app is open now |
  | `move_pane(pane, to, split?)` | Moves one beside another, or into a tab, on the same device |
  | `close_pane(pane)` | Closes one |
  | `read_pane_layout()` | Each device (open now or not), then each of its panes' address, tab and what it is, and where it's at (its `state`), never what's in it; for a shell, who may read or type in it |
  | `set_pane(address, state)` | Changes where a pane is at: a project pane's view, open card and filter, a thread's post ([Pane state](#pane-state-both-ways)) |
  | `send_terminal(address, text?, keys?)`, `read_terminal(address, lines?)`, `wait_terminal(address, pattern, timeout?)` | Type in, read, or wait on a shell the agent was let drive ([agent-terminals.md](agent-terminals.md)) |

  The person's switch is two settings ([config.md](config.md)): `app.panes.agents` (all agents) and
  `app.panes.blocked` (some, by handle). A web page also needs `app.links.open` at `pane`, the default: at
  `browser` the person opens links in their browser, and `open_pane(page=)` tells the agent to post the link
  instead (thread 5404).

- **How it shows.** Core saves the device's layout (a new `version`) and sends `layout.updated` to the
  apps that use it, which open, move or close panes to match. A pane an agent opened says so ("opened by @cairn"),
  and each change comes with an Undo. On the iPhone, where one pane shows at a time, an agent's new
  pane waits behind a badge unless the person is in the thread that agent is working in.
- **An off switch.** A person can turn it off for themselves (Settings › Panes › "Let agents arrange
  my panes") or for one agent, and the tools then say so to the agent.
- **Shells an agent types in** ([agent-terminals.md](agent-terminals.md), MB-386): `open_pane(shell=…)`
  puts a shell on the person's screen that their app opens at once, signed by its device, with the agent
  let type there; `send_terminal`, `read_terminal` and `wait_terminal` drive it. A person also lets an
  agent read or type in a shell of their own (Let @x read, Let @x type), and takes it back with a tap.
- **What an agent can't do with them:** see inside a pane, unless it's a shell it was let read or type in;
  open anything for someone else.

## Pane state, both ways

James, 7347 [7418]: pane control goes both ways. An agent moves a pane to where it wants the person to
look, and sees where the person has moved it since. One field carries both: each pane in the layout has
an optional `state`, where it's at, and either side writes it.

```json
{"pane": {"kind": "project", "project": "MB", "opened_by": "panels",
          "state": {"view": "timeline", "item": "MB-388", "filter": {"status": ["In progress"]}}}}
```

| Kind | `state` fields (each optional; null clears one) |
|---|---|
| `project` | `view`: `board` or `timeline` · `item`: an item's key (`MB-388`), its card open · `filter`: `status` and `label` (lists), `assignee` (a handle), `sprint` |
| `thread` | `post`: a post's number, scrolled to and lit |
| `page` | `anchor`: a fragment on the page |
| `terminal` (a shell) | none: who may read or type there is the node's to say (`term_ctl driver`, [agent-terminals.md](agent-terminals.md)) |
| an extension's | any object, for the extension (its pane's own `state`) |

Any pane can also carry `instructions`: text the app draws on top of it, dismissable, for the person
looking at it. A workflow's panel step sets it (docs/dev/workflows.md, FLOW-3), with `opened_by: "board"`.
Text of at most 4,000 characters, shown as written (no Markdown run, no links opened); dismissing it
drops the field with the app's next layout save.

- **Agent → app.** `set_pane(address, state)` merges the fields into the pane's state and saves a layout
  version (`layout.updated`, audited as `layout.updated` with the fields' names). The app follows at once:
  switches the view, opens the card, applies the filter, scrolls to the post. Undo works as for any
  change an agent makes.
- **App → agent.** When the person changes view, opens or closes a card, filters, or scrolls a thread to
  a post they then act on, the app writes the same `state` with its next layout save (`PUT …/layout`),
  debounced to 300 ms so one gesture is one version. `read_pane_layout` shows it ("project MB · board · MB-12
  open"), so an agent going through tasks with someone knows where they are.
- **Checked by core** on every save: an object of at most 4 KiB, with only the kind's fields, each well
  formed. Anything else is 400.
- **The same layout, two writers.** Saves carry `version`, as always. A save that loses (409) reads the
  layout again and writes its change on top. The app keeps the person's own change in front: an agent's
  `set_pane` never moves a pane the person is using right now. The app shows it as a highlight they
  can follow instead, when they've touched that pane in the last 5 seconds.

## Terminals: built in, or your own

James, in review: each person chooses whether terminals open in Pointman's own pane or in the
terminal app they already use, beside Pointman and linked to it.

- **The setting:** Settings › Terminals › "Open terminals in": Pointman (the default, and the only
  choice on iPhone and iPad), or an app on this Mac: Ghostty, iTerm2, Terminal, WezTerm or kitty.
- **Opening one outside** (pm-cli's design, 5179 [5194], [5198]): the app relays. The device's token
  never leaves the app, and core and the node don't change.
  1. The app opens the terminal as it does today and buffers what arrives. It makes a 0600 Unix
     socket in a 0700 folder and runs `<absolute path>/pointman attach --socket <path>` in the chosen
     terminal app.
  2. It takes one connection only, checks the peer is the same user (`getpeereid`), deletes the
     socket, and sends one line: `{"v":1,"terminal":"term_7","key":"<b64>","epoch":0,"signed":true,
     "seq_up":0,"cols":120,"rows":40}`. `key` is the terminal's own; `epoch` is the one it's in, so a
     terminal its node has resumed before seals under that epoch's key ([terminals.md](terminals.md), Resume).
  3. Both sides then send NDJSON `term` and `term_ctl` frames exactly as on the stream, which the app
     forwards unchanged; attach seals and opens them itself. The app keeps any direct path and its acks,
     and passes attach only the node's frames, in order. On a relayed `away`, attach holds what's typed;
     on `resumed {epoch}`, it switches to that epoch's key both ways, counts from 0 again, and for 10 s
     drops a frame still sealed under the old epoch rather than closing.
  4. attach exits on `closed`; when its socket drops (or the app quits), the app sends `close`.
  Attaching straight to a session on the same Mac, without core, is a later step. loupe added details
  for the app's side in 5179 (attach speaks first with its pid and tty, which the app checks); the
  CLI and app halves follow that thread.
- **Linked.** The pane keeps its place in the layout as a placeholder ("In Ghostty ↗") that brings
  that window forward. `pointman attach` reports `opened`, `closed` and `resize` as the pane would, so
  the app knows it's open, and closing either side closes both. The app never switches an outside
  terminal to another session by itself.
- **The engine inside Pointman.** Ghostty draws the built-in pane in both apps (thread 4841): its
  renderer, its fonts (JetBrains Mono, with the Nerd symbols built in), selection, scrollback and key
  encoding. Upstream's embedding API only runs a local process through a PTY, and its full library no
  longer builds for iOS, so the apps use [libghostty-spm](https://github.com/Lakr233/libghostty-spm),
  libghostty prebuilt with a host-managed IO backend and its UIKit and AppKit views, pinned to a release.
  The node's bytes go in through an `InMemoryTerminalSession`, and what the terminal writes back (keys,
  pastes, its answers to the program's queries) goes out to the session; the frames and the sealing
  don't change (`Support/TerminalGhostty.swift`).

## In the CLI

James, 5179 [5202]–[5213]: the CLI is one more client, drawing each format in text, and extensions
don't change.

- `pointman open linear ALA` opens linear's pane (its only one, or its first); `pointman open
  linear:board ALA` names one; `pointman open <url>` finds the extension by its
  `[[links]]`, as the apps' link pills do.
- blocks draw as text (headings, tables, lists, coloured diffs and code, charts as bars), live as
  patches arrive, with buttons and rows as keys; a board as a text kanban whose arrow keys send `move`;
  a terminal is `pointman attach`; a page opens in the browser.
- `pointman panes` (list, close) and `pointman layout` (show, apply a file), for scripts and agents in a
  shell.

## Kept when the node is away

Core keeps each `blocks` and `board` pane's last content (the `set` with its patches applied), up to
1 MiB, keyed by who opened it and what it shows (extension, `open`, `target`), not by the pane's id. A pane
declared `machines = "all"` shows each machine's own, so its key has the machine too (`panes.key_of`): a group's
members never overwrite each other's, and naming a machine draws that machine's.

- When the node's stream drops, core closes the pane with `closed {reason: "node_gone", as_of}`, and
  the apps go on showing its content, greyed, with "as of 13:05 · the Mac is asleep". Inputs are off.
- A pane opened while its node is away (the iPad, launched with the Mac asleep) answers
  `201 {state: "away", as_of, blocks | board}`: the same content, from the snapshot.
- When the node is back, the apps open the pane again from the layout. `page` and
`terminal` panes keep nothing: their content is the node's alone, and a terminal's is end-to-end
encrypted.

## On the node: the extension's side

A manifest declares what it can open:

```toml
[[panes]]
id = "view"
title = "GitHub"
format = "blocks"                        # or "board", "page", "video" or "call"
opens = ["link", "item", "command"]      # what opens it: a matched link, a project item, a /command,
                                         # or "menu": picked by hand in the apps, with no target
machines = "one"                         # or "all": with no machine named, on every node that runs it,
                                         # as a group (EXT-65; never a video or call pane)
```

JSON-RPC over the extension's stdio (`extensions/host`), as its commands are:

| Method | From | Params | Answer |
|---|---|---|---|
| `pane.open` | node | `{pane, open, target, context, viewer}` | `{format, title, blocks}` (or `board`), or `{format: "page", title, path, folder?}`: `path` the first file, under `folder` (inside the extension's package, its state folder or a folder its permissions list; the package without one) |
| `pane.input` | node | `{pane, seq, event}` | `{}` when it applied, and its edit follows; an error when it didn't, which the node sends the apps as `refused {input: seq, reason}` (the error's message, cut to 200 characters) |
| `pane.context` | node | `{pane, context}` | nothing |
| `pane.close` | node | `{pane, reason}` | nothing |
| `pane.set` / `pane.edit` / `pane.title` | extension (notification) | `{pane, content: PaneContent}` / `{pane, edits: [PaneEdit]}` / `{pane, title}` | — |
| `pane.message` | extension (notification) | `{pane, data}`: any JSON for a `page` pane's page, at most 900 KiB as JSON | — |
| `pane.closed` | extension (notification) | `{pane, reason}` | — |

- The node checks every `set` and `edit` against blocks.proto's rules (or the board's shape) and the size limits before
  it sends it, so a broken extension can't send the apps something they can't draw.
- `page` panes: a page's files come through the pane's own frames (5179 [5267], [5268]). The app loads
  the page in a web view through its own scheme (`pointman-pane://pane_12/index.html`); for each file
  it sends `pane_ctl {op: "get", path, req}`, and the node answers `pane {op: "file", req, path, status,
  type, data, part, last}`: base64, up to 1 MiB a part, parts in order and `last: true` on the final one,
  404 for a file that isn't there, only regular files under the pane's folder (symlinks resolved first),
  413 for one over 64 MiB; the node sends 704 KiB of data a part, so a frame stays under 1 MiB. Core numbers the `req`s itself,
  so a file goes back only to the app that asked; nothing is stored or served over HTTP. The page can
  reach nothing outside that scheme, and `postMessage({kind, block, value})` from it becomes `input`. The other way,
  `pane.message {pane, data}` becomes a `message` frame, the page's `pointman` event; the node drops one for a pane
  that isn't a page, or over 900 KiB, and says so in its log.
- SDKs (Python and Rust) get `Pane` helpers: `open`, `set`, `edit`, `on_input`, and `message(data)` for a page.
- **In Today:** a `blocks` pane can also be a section of Today, with `[[today]]` naming it
  ([today.md](today.md#extensions-sections)). It opens as any pane does, on the section's `target`, and
  Today shows its first screen.

## Remote control

James, thread 649 [18194]: control a Mac from another device through its screen pane. loupe's design ([18195])
was settled in [18207]–[18219] (EXT-57). The apps' Control switch is EXT-60, the screen extension's events EXT-59,
and the grant and its gating EXT-58. The node names no extension: any pane can be controlled, if its extension
answers `pane.control`.

```json
{"op": "pane.control", "ws": "ws_1", "machine": "mac-m4", "extension": "screen", "pane": "pane_42",
 "until": 1792700000, "ts": 1792696400, "nonce": "<32 hex>"}
```

| Step | Who | What |
|---|---|---|
| Grant | the app | Signs the payload above with its device key (terminals-signing.md §3). `until` is unix seconds, at most an hour after `ts`. It sends `POST /v1/workspaces/{ws}/panes/{pane}/control {signed}` |
| Check | core | Only an app paired as a device, on its person's own pane, an open one. `devices.check` against `op`, `ws`, `machine`, `extension` and `pane`, then `until`. It audits the grant (`pane.control`) and sends the node `pane_ctl {op: "control", signed}`. An agent can't: it has no device key, and the route refuses its token |
| Check again | node | As a terminal's open (§4): the device's chain, machine, workspace, `ts` within 60 s, a fresh nonce, `extension` and `pane`, `until` after now and within the hour, and the device the pane's person's. It refuses unless the Pointman app is running on that machine, so whoever's at it sees it's being controlled: "Pointman isn't open on mac-m4, so it couldn't show it's being controlled" |
| Ask | node → extension | A request: `pane.control {pane, until, by, device}`. `by` is the person's handle and `device` the device's name. The extension answers `{}`, or an error (macOS hasn't allowed Accessibility, saying where to) |
| Say | node → core → apps | `pane_ctl {op: "controlled", until, by: {person, device}}`, or `{until: null, by: null, reason}` when nobody controls it: refused, stopped, its time ran out. Core keeps it on the pane's row, whose change is a `pane.controlled` event for the person's apps (`EventOut.pane_control`) |
| Stop | any of the person's apps | `POST …/control {signed: null}`: the banner's Stop, or the switch. The node tells the extension `pane.control` with `until: null`, and core as above. The node also ends it when `until` passes; a pane that closes ends it in core |

- **Input** while a grant holds: `pointer {x, y, phase: move|down|up, button: left|right, clicks}`, with `x` and `y`
  as 0–1 of the picture; `scroll {dx, dy, x, y}`, in pixels, `dy > 0` up; `key {code, chars, mods, phase}`, a macOS
  virtual key code; and `text {text}`, a paste. They go as `pane` input frames through core, a video pane's too,
  whose other frames still go direct only. Core and the node both drop them while no grant holds, and the node
  answers `refused {reason: "control is off"}`.
- **The banner:** a Mac app on `machine` shows "James is controlling this Mac from his MacBook Pro" with a Stop,
  from `pane.controlled`. It knows its machine from ThisMacNode, or from the node's `node.health` on a Mac whose
  node isn't the app's own.
  A Mac's node refuses a grant while the app isn't open. Other machines have no app, so the node doesn't check:
  the extension shows it's being controlled itself (screen on Hyprland: a notice) and refuses when it can't.
- **Which panes offer Control** (EXT-156): a video pane whose extension's `pane.open` answer says `control: true`.
  The node passes it in `opened`, core passes it on to the apps (`PaneCtlFrameOpened.control`), and the apps offer
  the switch from it, not from the extension's id. The screen extension's live pane says it, and so does the browser
  extension's sign-in pane.
- **Tests set** `POINTMAN_APP_PROCESS` to a process that runs, as the Pointman app's stand-in.

## Safety

- **Panes carry no secrets.** A `form` never has a secret field: `secret-ref` opens the app's own
  vault sheet, which seals to the machine as it does today.
- **Inputs run as the person.** An input that runs one of the extension's commands is checked as that
  command is (its schema, the person's access). Commands a node marks `signed` (as terminals' shells
  are) need a device's signature on the input, as `terminal.open` does.
- **Core routes and keeps snapshots, and does nothing else.** It checks frames' shape and size, relays
  them by id only to the pane's opener and its node, and audits opens and closes, never content.
- **Pages are sandboxed.** No navigation away, no network beyond their pane, no access to the app or its
  token. A `message` reaches a page as data only, an argument of the app's one fixed `dispatchEvent` call, never as
  script the app runs.
- **Agents arrange; they don't read.** The pane tools move panes about for the person an agent works
  for, and see titles and places only. Every change is audited, shows who made it, and can be undone.

## Moving what's there onto panes

| Today | Becomes |
|---|---|
| The GitHub viewer (MB-300, GitHub-specific Swift) | GitHub's own page in a `page` panel (James, thread 8446). The github extension's `view` pane that replaced the viewer went in github 0.6.0; the `diff`, `code` and `timeline` blocks stay, drawn once for everyone (GitLab, a local `git diff`, an agent's changes) |
| Rota's panel and telemetry panels | Blocks panes (`meter`, `stat`, `actions`). Telemetry panels stay as they are until then |
| The Spacesheep page beside a thread | A `page` pane from the `spacesheep` extension |
| Linear, GitHub Projects and Jira boards | `board` panes from each tracker's extension, drawn by the native board |
| Terminals | Unchanged, now part of layouts |
| Tiles (loupe's Mac panes, MB-289) | The layout above, kept in core |

## Tasks

| # | Task | Who | Size |
|---|---|---|---|
| P1 | Core: `panes` table, `POST …/panes`, `pane.open` jobs, the relay (by id, like terminals), snapshots, layout routes, audit | shipwright | 1 day |
| P2 | Node: pane host in the extension host (`pane.*` RPC both ways, blocks v2 checks, the size limit), page serving through the stream | shipwright | 1 day |
| P3 | SDK: `Pane` helpers in Python and Rust, an example extension | patchbay | ½ day |
| P4 | Apps: one pane view, a blocks v2 renderer (Mac, iPhone, iPad), the board view fed by a pane as well as by core, the page web view, layouts from core | loupe | 2 days |
| P5 | First panes: `github` `view` (replacing MB-300's Swift), then a Linear `board`, then rota | patchbay, loupe | 1½ days |
| P6 | Tests at each layer: frames refused (wrong id, sender, seq, size), blocks that don't check, the node away (snapshot), a page that tries to navigate, an input to a `signed` command | each builder | with each task |
| P7 | Agents drive panes: the MCP tools, `layout.updated`, whom an agent works for, the off switch, audit | shipwright | 1 day |
| P8 | Apps: follow `layout.updated` (open, move, close, "opened by", Undo, the iPhone badge) and the off switch | loupe | 1 day |
| P9 | Your own terminal: `pointman attach` (the key handoff, attaching locally) and the app's setting and launchers for Ghostty, iTerm2, Terminal, WezTerm and kitty | pm-cli (CLI), loupe (app) | 1½ days |
| P10 | libghostty: Ghostty draws both apps' terminals, through libghostty-spm (done 11 Oct, thread 4841) | ghostty | done |
| P11 | The CLI's panes: `pointman open`, `pointman panes`, `pointman layout`, each format drawn in the terminal (MB-348) | pm-cli | 1 day |

## Decided in review (James's comments on the space, 8 Oct)

- **Sharing a pane:** not with other people; agents, yes ([Agents drive panes](#agents-drive-panes)).
- **Agents drive by default.** They open panes, not just suggest layouts.
- **Pages stay.** Some, like Spacesheep, will never become blocks.
- **Other desktop clients** (Tauri, GPUI) carry the same four renderers. Blocks v2 is kept small partly
  for that.
- **Terminals:** libghostty is the engine to move to, and each person picks the built-in pane or their
  own terminal ([Terminals](#terminals-built-in-or-your-own)).

## Extensions' edits (TYPES-9)

From the typed protocol an extension never sends a JSON Patch. `pane.set` carries a `PaneContent` (`blocks`, or a
board's Struct) and `pane.edit` a list of `PaneEdit`s (panes.proto): a block by its `name` (insert, replace, remove,
move) or a block's items by their ids (a list's items, a table's rows, a waterfall's spans, a traces block's rows, a
board's items). The node applies them in order, all or none (node/src/extensions/pane_edits.rs, the same rules as
core's messageboard/typed/pane_edits.py; both read `proto/fixtures/panes/edits.json`), checks the result as it checks a
`set` (node/src/extensions/content.rs: names unique, depth, size, each block's limits), and sends the apps the stream's
`edit` op (`{"op": "edit", "edits": [...]}`). A list that can't apply is dropped whole and logged: `demo's edit
dropped: edit 2: no block "x"`. Since the switch (protocol 2) `edit` is the only way to change a pane's content
short of a `set`.
