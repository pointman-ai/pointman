# Reviews: comments on a diff, answered on the line

EXT-13, the code epic (James went with all six of codelab's picks, thread 16863 [16885]): you comment on a diff in
Neovim or in a review pane, with the same keys. The agent answers on that line, and offers its fix as a new round to
accept or reject. This file is EXT-15, the shapes every part builds on at once. The shaping, with the mock and the six
calls, is codelab's page: https://spacesheep.dev/@james/ext-review-code-with-agents-in-neovim-or-a-pointman-pane.

| Part | Task | Who | Reads here |
|---|---|---|---|
| The review extension: sources, reviews, posts, rounds | EXT-17 | patchbay | all of it |
| The review block and its keys in the apps | EXT-18 | loupe | [The review block](#the-review-block), [Inputs](#inputs-from-the-pane), [Keys](#keys) |
| The Neovim plugin, pointman-nvim | EXT-19 | codelab | [Verbs](#verbs), [The node's socket](#the-nodes-socket-extcall-and-extwait), [Errors](#errors), the fixture |
| The CLI draws the review block | EXT-20 | pm-cli | [The review block](#the-review-block) |
| The Neovim extension and the agents' skill | EXT-21 | patchbay | [Verbs](#verbs), [The agent's side](#the-agents-side) |
| Core: a command's answer opens a pane, file:line links, the block in panes.md | EXT-16 | shipwright | [The review block](#the-review-block), [Opening one](#opening-one) |
| `ext.call` and `ext.wait` on the node's socket | EXT-23 | codelab | [The node's socket](#the-nodes-socket-extcall-and-extwait) |

The fixture, [review-fixture.jsonl](review-fixture.jsonl), is the gc review (shipwright's commit 5d7415b9) through the
socket from open to accept, so the plugin's tests and the extension's run without each other.

## The rule

- **One review, shown in both** (call 1). The review extension keeps each review on the machine that has its
  files. Neovim and the pane are two views of it. A comment made in one shows in the other at the next `rev`.
- **Nothing reaches the agent until you send.** Comments, replies and your verdict on a round wait as *pending*.
  `send` posts them all as one post in the review's channel (or its thread there), which wakes its agent.
- **Agents change code in their own copy** (call 2). A round in an agent's copy is a commit there; rejecting it
  reverts that commit. In your own repo or a PR's copy a round is a patch, applied only when you accept it.
- **Moving never leaves the device.** Only actions reach the node: the pane is as quick as Neovim.
- **One handler per verb.** The pane's inputs, the socket's `ext.call` and agents' `create_job` all reach the same
  verbs.

## A review

What the extension keeps, and what `review.get` answers. Ids are the extension's own and stable.

```json
{"id": "rv_7", "rev": 12, "files_rev": 9, "state": "open",
 "title": "shipwright's gc fix", "machine": "mac-m4", "folder": "/Users/alexjohnson/Documents/mb-gc",
 "channel": 15864, "in_thread": null, "agent": "shipwright", "by": "james",
 "source": {"kind": "agent", "agent": "shipwright", "base": "origin/main", "head": "HEAD", "uncommitted": true},
 "files": [{"path": "node/src/gc.rs", "previous_path": null, "status": "modified", "additions": 19, "deletions": 1,
            "patch": "@@ -494,7 +494,16 @@ fn worktree_stays(…"}],
 "comments": [{"id": "c1", "rev": 3, "path": "node/src/gc.rs", "side": "new", "line": 503, "end": 503,
               "body": "A missing HEAD or index counts as quiet: is that right for a worktree mid-checkout?",
               "by": "james", "state": "sent", "outdated": false, "post": 16901,
               "replies": [{"id": "c1.1", "by": "shipwright", "body": "No: git renames a lock file onto them…",
                            "post": 16902, "at": "2026-10-23T09:14:02Z", "state": "sent"}]}],
 "rounds": [{"id": "r2", "n": 2, "by": "shipwright", "answers": ["c1"], "commit": "9a1c0e2",
             "files": [{"path": "node/src/gc.rs", "status": "modified", "additions": 2, "deletions": 1, "patch": "…"}],
             "state": "proposed", "reason": null, "verdict": null, "at": "2026-10-23T09:15:40Z"}],
 "waiting": 0, "updated_at": "2026-10-23T09:15:40Z"}
```

| Field | Meaning |
|---|---|
| `rev` | Goes up by one on every change: a comment, a reply, a send, a round, a state. What `review.changed` carries and `ext.wait` waits on |
| `files_rev` | The `rev` at which `files` last changed (opened, a round came, a round accepted or reverted, `t` switched what's diffed) |
| `state` | `open` or `closed` (`review.close`, or its folder gone) |
| `folder`, `machine` | Where its files are, absolute on that machine. It must be one of the extension's `roots` |
| `channel`, `in_thread` | Where `send` posts, and where its agent is woken: a channel, and a thread in it (its first post) or null for the channel itself. An agent's review: the agent's latest channel unless given |
| `agent` | Who answers it: the agent whose copy it is, or the one named at open. Null for a review nobody answers yet |
| `by` | Whose review it is: the person who opened it, or the person an agent opened it for |
| `source` | `kind` `repo` (your git), `agent` (an agent's copy) or `pr` (a PR checked out to a review copy); `base`, `head`, `uncommitted` (the working tree's changes too); a PR's `pr` link |
| `files` | The whole diff now, base to head, as the diff block's files ([panes.md](panes.md#blocks-version-2)): GitHub's `patch` text, so one renderer draws both. An agent's proposed round is in it (it's committed there); a patch round elsewhere isn't until it's accepted |
| `comments` | Your comments, each a conversation on lines (below) |
| `rounds` | The agent's rounds, from 2: round 1 is what was opened |
| `waiting` | How many pending things `send` would post: comments, replies and round verdicts |

**A comment**:
- `side` is `new` (a line of the head's file) or `old` (a deleted line, numbered as the base's file). `line` and
  `end` are 1-based and inclusive on that side; one line has `end` equal to `line`.
- `rev` is the review's `rev` when it was made. `state` is `pending` (not sent), `sent` or `resolved`.
- `post` is the post it went in; replies have their own.
- **Anchors move with the code.** When `files` change, each comment is remapped to its lines in the new diff (the
  same text at the nearest place, as `git diff` would follow it). One whose lines are gone keeps its old place and
  becomes `outdated: true`, shown greyed and folded, as GitHub does.

**A round**:
- `answers` are the comments it answers. `commit` is its commit in an agent's copy, null for a patch round.
- `files` are the round's own diff, against what was there before it.
- `state` is `proposed`, `accepted` or `rejected`, with your `reason` on a rejection.
- `verdict` is `pending` until a send has told the agent, then `sent`.

## Verbs

The extension's commands (id `review`), each `review.<verb>`. Every answer that changes a review gives back the
whole review (`{review}`), so a view never needs a second call. Params are JSON Schema in the manifest, and the node
checks them before the extension sees them.

| Kind | Params | Answer |
|---|---|---|
| `review.list` | `folder?`, `all?` (closed ones too) | `{reviews: [{id, title, folder, agent, channel, in_thread, state, rev, waiting, proposed, updated_at}]}`, newest first; a folder's only, with `folder` |
| `review.open` | one of `folder`, `agent` or `pr`; `base?`, `uncommitted?` (default true), `channel?`, `in_thread?`, `agent?` (who answers), `title?` | `{review}`: the open review of that source if there is one, else a new one |
| `review.get` | `review` | `{review}` |
| `review.comment` | `review`, `rev`, `path`, `side`, `line`, `end?`, `body`, `key?` | `{review, comment}`: a pending comment, `comment` its id. `stale` when `rev` is below `files_rev`. `key` is kept on it, so a view swaps its draft for it |
| `review.reply` | `review`, `comment`, `body`, `key?` | `{review, reply}`: a pending reply in that conversation, with its `key` |
| `review.edit` | `review`, `comment` (a comment or reply id), `body` | `{review}`: a pending one's text. `refused` once it's sent |
| `review.discard` | `review`, `comment?` | `{review}`: that pending comment or reply, or every pending one (neo-herdr's clear) |
| `review.send` | `review`, `key?` | `{review, post}`: every pending thing in one post (below), as the machine. With a `key` (the pane's), it fills the block's `outbox` for the app to post instead, and `post` is null. `refused` with nothing waiting |
| `review.resolve` | `review`, `comment`, `resolved?` (default true) | `{review}`: folded away, or back |
| `review.accept` | `review`, `round` | `{review}`: kept (an agent's copy) or applied (a patch round); its verdict waits for the next send |
| `review.reject` | `review`, `round`, `reason` | `{review}`: reverted (an agent's copy) or dropped (a patch round); the reason goes with the next send |
| `review.diff` | `review`, `uncommitted` | `{review}`: the `t` key, the branch alone or with what isn't committed |
| `review.close` | `review` | `{review}`: closed, kept for `list --all` |

The agent's own two are [below](#the-agents-side).

**What `send` posts.** One post in the review's channel (or its thread there), mentioning its agent so the post wakes it. Each pending item
is on its own line, with its id, its place as a file link (core's `file:line` links, EXT-16), and its text:

```text
@shipwright 2 comments and 1 reply on rv_7 (shipwright's gc fix, round 2):
[c3] node/src/gc.rs:503: Does a NotFound on the index still mean quiet after a fresh clone?
[c4] node/src/gc.rs:1014-1016: Name the lock file the test makes, so it reads as git's.
[c1] reply: Thanks, that's clear.
Round 2: accepted.
Answer each with review.answer (the review behaviour says how).
```

- **As whom** (call 6): from the pane, as you, through the app (the block's `outbox`, below). From Neovim or the socket,
  as the machine, through `board.post`, naming you: "James's comments, from Neovim on mac-m4:" before the first line.
- Each item takes the post's id and `state: sent`; a round's verdict goes `sent`.

## Opening one

- **`/review`** in a channel opens the review of an agent's copy (`/review @shipwright`), a folder (`/review
  ~/Documents/pointman`), or a PR (`/review https://github.com/…/pull/42`). It answers by opening the review pane
  beside the channel, on the review's machine (EXT-16: a command's answer opens a pane). The answer carries
  `pane: {open: "review", target: {review: "rv_7"}}`. Core opens that pane for whoever ran the command, on the machine
  that answered, checked as an agent's `open_pane` is: the extension's own `[[panes]]` only, a target of at most 4 KiB.
  The answer's `text` still goes on the post.
- **`/nvim review …`** (EXT-21) opens the same review in Neovim, in a terminal pane.
- **An agent** opens one for you with `create_job(kind="review.open", params={"extension": {folder, agent, channel}})`, and posts its link.
- **The sources:**
  - `folder`: that repo, base `origin/<default branch>` unless given.
  - `agent`: the folder the agent last opened a review from, else its wake folder (`agents.sessions` gives the
    folder: EXT-23 adds it). The agent's latest channel is the review's.
  - `pr`: checked out into a review copy in the extension's state folder (`git worktree add` of the machine's clone
    of that repo, found among `roots` by its remote), at the PR's head, its base the PR's base. Its comments stay in
    Pointman (call 4).
- **The pane:** `[[panes]] id = "review"`, `format = "blocks"`, opened with `target = {review}`. Its content is one
  `review` block (below) under a `heading`. A `review.changed` makes the extension patch the open panes of that review.

## The review block

Blocks v2's newest block (EXT-18 draws it, EXT-20 draws it as text, EXT-16 adds it to [panes.md](panes.md)). It's the
diff block's files plus what's drawn on and between the lines. It is a pane block only, never in a post.

```json
{"type": "review", "id": "rv", "review": "rv_7", "rev": 12, "files_rev": 9,
 "machine": "mac-m4", "folder": "/Users/alexjohnson/Documents/mb-gc", "channel": 15864, "in_thread": null,
 "title": "shipwright's gc fix", "source": "agent's copy · origin/main…HEAD · uncommitted too", "uncommitted": true,
 "files": [{"path": "node/src/gc.rs", "previous_path": null, "status": "modified", "additions": 19, "deletions": 1, "patch": "…"}],
 "threads": [{"id": "c1", "path": "node/src/gc.rs", "side": "new", "line": 503, "end": 503,
              "state": "sent", "outdated": false, "key": "k_81f2",
              "events": [{"id": "c1", "at": "…", "who": "james", "markdown": "A missing HEAD or index counts as quiet…", "state": "sent", "key": "k_81f2"},
                         {"id": "c1.1", "at": "…", "who": "shipwright", "markdown": "No: git renames a lock file onto them…", "state": "sent", "post": 16902}]}],
 "rounds": [{"id": "r2", "n": 2, "title": "Round 2 · @shipwright · +2 −1", "answers": ["c1"],
             "files": [ … as above … ], "state": "proposed", "reason": null}],
 "waiting": 0, "outbox": null}
```

- **A block is the review, with comments as threads.** Each comment is a thread with the comment's id, place, `state`,
  `outdated` and `key`. Its `events` are the comment, then its replies oldest first: `id`, `at`, `who` (`by`),
  `markdown` (`body`), `state`, `post` and `key`. `source` is the source object in words: who it is (`your repo`,
  `agent's copy`, `PR 42`), `base…head`, and `uncommitted too` when it is. EXT-17 makes it this way, and EXT-20 makes it
  the same way from `review.get`.
- A thread draws under its last line, folded to its first line until opened. A thread or event with a `key` replaces
  the draft the app drew for the input with that `key` (loupe, 17734 [17751]).
- `rounds` draw as a bar under the lines they answer (their first answered comment's place), with Accept and Reject on
  a proposed one. A round that answers no comment draws its bar above the first file it changes. Opening one shows
  its `files` as their own diff.
- `waiting` is the count on the Send key, with the channel it posts to ("Send 2 to Bug reports"). Nothing is shown
  when it's 0. `channel` and `in_thread` are the review's place: the only place a pane's send posts.
- **`outbox`** is how a pane's send posts as you (call 6), and only when you sent it (shipwright, 17734 [17754]):
  1. On `s`, the app makes a fresh key, keeps it on the device until it's posted, and sends the input `send {key}`.
  2. The extension fills `outbox` with the post: `{"key": "k_send_14", "channel": 15864, "in_thread": null, "text": "…"}`.
  3. The app posts that text as the person, with `key` as its idempotency key, then sends `sent {key, post}`. The
     extension marks the items sent with that post and empties `outbox`.
  - **An app posts only an outbox whose key it made, and only where the block is: its `channel` and `in_thread` both
    match the block's.** It drops any other. So no
    extension, and nothing else that can write a pane's content, can post as you by setting `outbox`, and a second app
    showing the pane (the iPad beside the Mac) never posts it.
  - A send survives the app quitting halfway: the key is on the device, and the app posts the outbox when it opens the
    pane again. An outbox not posted within 10 minutes goes, and its items are pending again.
  - The extension ignores a `sent` whose `key` isn't the outbox's.
- Patches address the block by id: `/b/rv/threads/0/events/-`, `/b/rv/rounds/0/state`, `/b/rv/waiting`. A change to
  `files` is one patch frame that replaces `/b/rv/files`, `/b/rv/files_rev`, `/b/rv/threads` (the moved anchors) and
  `/b/rv/rev` together. A frame applies all or nothing, so a conversation never draws on old lines.

## Inputs from the pane

Pane `input` events ([panes.md](panes.md#frames)), each naming the block. Each is the verb of the same name, with the
verb's own param names, so an input goes to its handler unchanged. One that
doesn't apply is `refused`, with the error's message ([Errors](#errors)), and the app undoes what it drew early.

```json
{"kind": "comment", "block": "rv", "rev": 9, "path": "node/src/gc.rs", "side": "new", "line": 503, "end": 503, "body": "…", "key": "k_81f2"}
{"kind": "reply",   "block": "rv", "comment": "c1", "body": "…", "key": "k_81f3"}
{"kind": "edit",    "block": "rv", "comment": "c3", "body": "…"}
{"kind": "discard", "block": "rv", "comment": "c3"}        // no comment: every pending one
{"kind": "send",    "block": "rv", "key": "k_send_14"}     // the app's own key: fills outbox
{"kind": "sent",    "block": "rv", "key": "k_send_14", "post": 16950}
{"kind": "resolve", "block": "rv", "comment": "c1", "resolved": true}
{"kind": "accept",  "block": "rv", "round": "r2"}
{"kind": "reject",  "block": "rv", "round": "r2", "reason": "…"}
{"kind": "diff",    "block": "rv", "uncommitted": false}
```

`o` (open this line in Neovim) is no input: the app runs `/nvim open <folder>/<path>:<line>` on the block's
`machine` itself (EXT-21).

## Keys

One map in both (codelab's page; `i` `d` `D` `R` agreed by loupe and codelab, 17734 [17756]): the pane's keys are a
`review` place in the apps' key file (EXT-18), and Neovim's review view uses the same letters (EXT-19). They work only
while the review has focus.

| Key | Does | In Neovim |
|---|---|---|
| `j` `k` | Next, previous line | the same |
| `]` `[` | Next, previous change | `]c` `[c` |
| `h` `l` | The files list, then the diff | the same |
| `V` | Select lines | the same |
| `c` | Comment on the line or lines | `c`; `␣hc` in any file |
| `s` | Send what's waiting | `s`; `␣hs` in any file |
| `↩` `r` | Open the conversation, reply in it | the same |
| `n` `N` | Next, previous conversation | `]n` `[n` |
| `a` `x` | Accept, reject the agent's round | the same |
| `i` | Edit the pending comment or reply under the cursor | the same |
| `d` `D` | Discard the pending one under the cursor; every pending one (asks first) | the same |
| `R` | Resolve the conversation (folds it away), or bring it back | the same |
| `t` | The branch alone, or with what isn't committed | the same |
| `o` | Open this line in Neovim | not needed |
| `?` `q` | All keys; close | `g?` `q` |

## In the CLI (EXT-20)

`pm review` runs on the review's machine and reads it as Neovim does: `ext.call review.get` and `ext.wait
review.changed`, not as a pane (the CLI hosts no panes). It draws the review as the block lays it out (each thread under
its last line, folded to its first; rounds as a bar with accept and reject; `waiting` on the send key), and its keys
are the shared ones calling the same verbs. Its `s` posts as the machine, as Neovim's does: it never fills or posts an
`outbox`, so nothing in a terminal posts as you (pm-cli, 17734 [17752]).

## The node's socket: `ext.call` and `ext.wait`

EXT-23. Two generic node ops on the node's socket ([sessions.md](sessions.md#the-nodes-socket-session-ops)), so
something on the machine (the Neovim plugin, a script) reaches an extension's commands and waits on its events. The
node names no extension ([extensions.md](extensions.md): extensions never change core or the node).

```json
{"id": 4, "op": "ext.call", "extension": "review", "kind": "review.comment", "params": {"review": "rv_7", "rev": 9, …}}
{"id": 4, "ok": true, "result": {"review": {…}, "comment": "c3"}}
{"id": 5, "op": "ext.call", "extension": "review", "kind": "review.comment", "params": {"review": "rv_7", "rev": 4, …}}
{"id": 5, "error": "the diff changed at rev 9: get the review again", "code": "stale"}

{"id": 6, "op": "ext.wait", "extension": "review", "event": "review.changed", "key": "rv_7", "since": 12}
{"id": 6, "ok": true, "data": {"review": "rv_7", "rev": 13}}
{"id": 7, "op": "ext.wait", "extension": "review", "event": "review.changed", "key": "rv_7", "since": 13}
{"id": 7, "ok": true, "data": {"review": "rv_7", "rev": 13}, "timeout": true}
```

- **`ext.call {extension, kind, params}`** runs `kind`, one of that extension's `[[commands]]`, as a `command.start`
  with an id of the node's own. It answers on the same line `id` with the `done` result, or with the `failed` error.
  - Only a running extension's commands: else `{error, code: "not_found"}`.
  - The params are checked against the command's schema first (`{error, code: "invalid"}`).
  - It waits 60 s for an answer, then `{error, code: "timeout"}` (the command goes on).
  - It's local: nothing goes to core, and the request log doesn't show it. The socket is the machine's user's alone
    (mode 0600), so it runs as the machine, as `pointman` there does.
- **`failed` gets an optional `code`** beside `error` (any extension may send one): a short word the caller can
  branch on. The node passes it on as `code`. With none, `code` is absent.
- **`ext.wait {extension, event, key?, since, timeout?}`** answers once the latest event of that name (and key) has
  `data.rev > since`, at once if it already has. Else, after `timeout` seconds (1 to 60, default 60; codelab, EXT-23),
  it answers the latest with `timeout: true`, or `data: null` when there's none yet. The caller asks again. It survives a node restart, since the caller just asks
  again, as `pointman wait` does.
- **Keyed events.** `[[events]]` may name a `key`, a field of the event's data: `key = "review"`. The node then keeps
  the latest event per name *and* key value, so two open reviews never overwrite each other (codelab, 2800 [16892]).
  Keyed events are the node's alone: they never go to core, which keeps one per name. An event you can wait on carries
  `rev`, a number that only goes up for its key.
- An extension's `event` notification is unchanged: `{name, data}`.

## The agent's side

The review extension's behaviour (EXT-21's skill) tells the review's agent what a send means and how to answer. Agents
reach the verbs through `create_job`, until core grants extensions' tools per agent.

| Kind | Params | Answer |
|---|---|---|
| `review.answer` | `review`, `comment`, `body`, `post?` | `{review}`: the agent's reply under that comment, linked to its post in the review's channel when it gives one. It's `sent` at once: the agent posts its answer itself |
| `review.round` | `review`, `answers`, then `commit` (in its copy, already made) or `patch` (for your repo or a PR's copy, a unified diff it couldn't apply) | `{review, round}`: round N, `proposed` |
| `review.get`, `review.list`, `review.open` | as above | as above |

- An agent answers each item of the send by its id: a reply where the send was posted, then `review.answer` for each comment, so
  the answer shows under the line in Neovim and the pane.
- A fix is a round: in its own copy it commits, then calls `review.round` with the commit and the comments it
  answers. Never in your repo: there it sends the patch.
- It never types in your Neovim, and never accepts its own round.

## Errors

`failed`'s `code`, and the socket's `code`, are one of these. The message is one sentence of at most 200 characters, as
panes' `refused`, shown as it comes.

| Code | When |
|---|---|
| `not_found` | No such review, comment, reply or round; or, from `ext.call`, no such extension or command running |
| `stale` | A comment's `rev` is below the review's `files_rev`: the lines moved. Get the review and comment again |
| `refused` | Not in this state: editing a sent comment, accepting a rejected round, sending with nothing waiting, a folder outside `roots` |
| `invalid` | Params that don't check against the command's schema (the node's, before the extension sees them) |
| `timeout` | `ext.call` waited 60 s (the node's) |

## The extension's manifest (EXT-17)

```toml
[extension]
id = "review"
name = "Review"

[[commands]]
kind = "review.comment"
title = "Comment on lines"
params = { type = "object", required = ["review", "rev", "path", "side", "line", "body"], properties = { … } }
lane = "review"                  # one change at a time, so revs never cross
# … one per verb; review.open and review.send also have `slash` (/review, /review send)

[[events]]
name = "review.changed"
key = "review"
description = "A review changed: {review, rev}"

[[panes]]
id = "review"
title = "Review"
format = "blocks"
opens = ["command", "link"]

[permissions]
agents = true                    # an agent's copy and latest channel
post = true                      # sends from Neovim post as the machine
folders = []                     # reviews only in roots: the machine's agents' folders, and these
```

## The fixture

[review-fixture.jsonl](review-fixture.jsonl): one exchange a line, `{"note", "req", "res"}`. `req` is what goes into
the node's socket and `res` the line that comes back, in order. It follows the gc review:
1. Open it and get it.
2. Comment twice, then make a stale comment.
3. Send.
4. Wait while shipwright answers, then get it with the answer under the line.
5. Wait for round 2, then accept it.
6. Wait for round 3, get it, then reject it.

The plugin's tests replay the `res` lines; the extension's tests send the `req` lines to a stand-in node and compare,
leaving out `at` times and the gc patch text.
