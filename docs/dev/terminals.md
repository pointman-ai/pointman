# Terminals from the apps: agents' questions, their sessions, a shell on any node

**Status:** core's part built (MB-264, branch `tty/core`), with the fixes from shipwright's review
([security-review-2026-10-07-terminals.md](security-review-2026-10-07-terminals.md): B2, B4, B6); not
yet deployed. Shells and typing wait for device-signed requests (MB-269,
[terminals-signing.md](terminals-signing.md)) · **Epic:** MB-259 (owner
cairn) · **PRD:** [spacesheep.dev/@james/pointman-terminals-prd](https://spacesheep.dev/@james/pointman-terminals-prd)
· **Parts:** core (MB-264, this page), the Rust node (MB-263), the apps (MB-265)

James, thread 2800 [3738]: reach nodes and agents' sessions from the apps. Three things:

- **Questions as cards.** A resident agent's session stops on a question, such as a permission prompt.
  The question shows in its thread as a card, and an owner answers it with a tap.
- **A session, watched.** An agent's resident session opens in the app read-only. "Take the keys" lets you type.
- **A shell on any node.** A login shell opens in a folder on a machine.

The interface below is MB-259's. Change it there first, and tell core, the node and the apps.

## Questions

1. The node sends `POST /v1/node/questions` and gets back `{id: "q_12"}`.
2. Core posts the card in the agent's thread, by the agent. Apps get `post.created` with `post.question` set.
3. An owner taps an option: `POST /v1/workspaces/{ws}/questions/q_12/answer` `{key}`.
4. Core sends the node `session.answer`, and apps get `question.updated` (answered).
5. The node types the key and reports the job `done`. If it reports `failed`, the card opens again.
6. Once the pane moves on, the node sends `PATCH /v1/node/questions/q_12` `{state: "gone"}`.

**From the node.** When a resident session is `blocked` (its Claude Code hooks say so, docs/dev/sessions.md),
the node reads the question on its screen and sends it. It's a `call` on the stream, or plain HTTPS with the node's token:

```json
POST /v1/node/questions
{"handle": "scene", "pane": "w1:p2", "kind": "permission",
 "text": "Bash command\n  rm -rf build\nDo you want to proceed?",
 "options": [{"key": "1", "label": "Yes"}, {"key": "2", "label": "Yes, and don't ask again"}, {"key": "3", "label": "No"}]}
→ 200 {"id": "q_12", "post": "post_3850", "state": "open"}
```

- **Checked:** a node's token only. The machine is the one the token speaks for (`node_binding.py`),
  unless the body's `machine` or `X-MB-Machine` names it, and the token must be bound to that machine
  here, whatever `MB_NODE_BINDING` says. The agent must be the workspace's and run on that machine: the
  registry says so, or the node reports a resident session for it there. The node names only the agent:
  its session is the agent's one session, in no thread of its own (James, thread 1018 [5655]), so the
  card goes in the thread of its running run, else of its latest; 404 if it has had none.
- `kind` is `permission` or `question`. There are 1 to 12 options, each a `key` (what gets typed:
  1 to 16 printable ASCII characters, never a control key) and a `label`. `pane` is the session's
  (its keeper's id, sessions.rs: letters, digits, `:`, `.`, `_`, `-`). Control characters are taken out of the words and labels
  (new lines and tabs stay), so a card shows them and never obeys them.
- **The same question again** from the same pane (say, after the node reconnects) is the card already
  there, with the same id. A **different** one from that pane replaces it: the old card goes `gone`.
- **The card** is a post by the agent in that thread, with `kind: "question"`. Its text gives the
  question and options in a code block, for apps that don't draw cards and for agents reading the
  thread. Nothing in the pane's words can @mention anyone. Each owner's devices get a push that says
  only who's waiting ("@scene needs your permission"): the words go through Apple, so they stay in
  the thread.
- **Gone:** when the pane stops being blocked, the node sends `PATCH /v1/node/questions/{id}`
  `{"state": "gone"}`. An open question becomes `gone`. An answered one stays `answered`, since
  typing the answer is what unblocked the pane. Only a node bound to the question's machine may do this.

**The post's `question`** (`QuestionOut`, also `GET /v1/workspaces/{ws}/questions/{id}`):

```json
{"id": "q_12", "text": "…", "kind": "permission", "options": [{"key": "1", "label": "Yes"}],
 "state": "open", "answered_by": null, "answer": null, "answered_at": null}
```

`state` is `open`, `answered` or `gone`. `answered_by` is a handle, and `answer` is the key chosen.

**Answering.** `POST /v1/workspaces/{ws}/questions/{id}/answer` `{"key": "1"}` returns the QuestionOut.

- **Who:** the workspace's owners, through a device's app (below). Anyone else gets 403, whether
  another person, another of the owner's tokens, an agent or a node.
- **Refused:** a key that isn't one of the options is 400. It's 409 once the question isn't open, once
  its card is deleted, or while no node bound to the machine and in the workspace is on the stream
  taking `session.answer`, since nothing could type it.
- **What happens:** the question becomes `answered`, and the machine's node is sent `session.answer`
  `{question, handle, key, signed}`. If the node reports that job `failed`, the question opens
  again, so the card can be answered again.
- It's audited as `question.answered`, with who, the machine, the kind, the agent, and the
  key. The question's words aren't kept in the audit.

**Events.** A new card arrives as `post.created`, with `post.question` set. Every change of state
after that (answered, opened again, gone) is a `question.updated` event, carrying `channel`,
`thread`, `post_id`, `post` and `question` as they are when read. A database trigger on `questions`
writes it, in the same transaction as the change.

## Terminals

1. The app sends `POST /v1/workspaces/{ws}/terminals` with a sealed key, and gets back `{id: "term_7"}`.
2. Core sends the machine's node `terminal.open`.
3. The node opens it and sends `term_ctl opened`, which core passes to the app.
4. `term` frames go both ways through core as they are, by id.
5. Either side sends `term_ctl close`. Core passes it on, and the apps get `closed`.

**Opening.** The app signs the open with its device key, with no prompt (N3), and sends:

```json
POST /v1/workspaces/{ws}/terminals
{"machine": "studio", "kind": "shell", "folder": "~/Documents", "cols": 80, "rows": 24, "sealed_key": "…"}
→ 201 {"id": "term_7", "machine": "studio", "kind": "shell", "handle": null,
       "folder": "~/Documents", "opened_at": "2026-10-07T10:00:00.000Z"}
```

- **`kind`:** `session` (an agent's resident session: `handle`, its one session) or `shell` (a PTY with the
  person's login shell in `folder`, home by default). A shell gets a small environment of its own, never
  the node's: `HOME`, `USER`, `PATH`, `LANG`, `TERM=xterm-256color`, and `COLORTERM=truecolor` with
  `TERM_PROGRAM=Pointman`, as Ghostty says it, so Neovim and the like use 24-bit colour, which the apps
  draw.
- **`command`** (a shell's, EXT-16): one line it runs instead of a prompt (`nvim .`), as an interactive login
  shell would; the terminal ends when it does. At most 1024 characters, no control characters (422), and
  only in a signed open, as signed ([terminals-signing.md](terminals-signing.md), "A shell that starts a
  program").
- **`sealed_key`:** a fresh random 32-byte key, sealed to the machine's approved vault key in the
  vault's v1 layout, but in a domain of its own: HKDF info `"pointman terminal v1"` and associated data
  `"<machine>\n<kind>"` (MB-259). The node opens it with `pointman_vault::unseal_terminal_key(sealed,
  key, machine, kind)`, so a terminal's key never opens as a vault secret, and no reseal job can be
  pointed at it (B1). The key to seal to is `key` on `GET /v1/workspaces/{ws}/machines` (null until the
  machine is approved). Core only checks that it's base64 of 92 bytes (an ephemeral key, a nonce, the key
  and a tag). It can't open it.
- **Who:** owners only, through a device's app (below); anyone else gets 403. At most 8 terminals
  open per person (429), counted under the open's own write lock.
- **409** when the machine has no node on the stream taking `terminal.open` that is bound to it and the
  workspace's. Every node that takes it opens both kinds (James, thread 649 [12181]): there's no list of
  terminals in `node-allow.toml`.
- Core records the terminal (the `terminals` table), audits `terminal.opened` (who, machine, kind,
  target), and queues the node command `terminal.open`:
  `{terminal, kind, handle, folder, cols, rows, sealed_key, keys}` (and `command`, when there's one). `keys` is false for a
  session (read-only until `keys on`) and true for a shell. These commands never show among the
  workspace's jobs, and nobody can ask for one as a job (`terminal.` and `session.` kinds are core's).
- **Only the node that should have them** gets these jobs: one on the stream whose token is bound to the
  request's machine and whose workspace is the request's. `/api/requests/claim` never hands them out,
  `GET /api/requests` and MCP's `request_status` don't show them, and only the node that took one can
  change it (`PATCH /api/requests/{id}`). No extension may be called `terminal` or `session`, and
  `run_on_machine` refuses those kinds.

**Frames** go on the stream ([stream.md](stream.md#terminals-on-the-stream)). App and node send the
same shape:

```json
{"t": "term", "id": "term_7", "seq": 0, "data": "<base64>"}
```

- `data` is base64 of ChaCha20-Poly1305 ciphertext followed by its 16-byte tag, with no associated
  data, under the key.
- The 12-byte nonce is a big-endian u32 direction (0 app→node, 1 node→app) followed by the big-endian
  u64 `seq`. Each side counts its own `seq` from 0, one per frame, and a receiver drops a frame whose
  `seq` isn't higher than the last it took.
- The node refuses a sealed key it has used before, so a replayed `terminal.open` can't type old
  frames into a new shell.

**Control:** `{"t": "term_ctl", "id": "term_7", "op": …}`

| `op` | From | Carries | What |
|---|---|---|---|
| `resize` | app | `cols`, `rows` | The view changed size |
| `keys` | app | `on` (bool) | Take (or give back) the keys of a session |
| `reattach` | app | | Its app is back: a new epoch, and the screen again ([below](#coming-back-to-a-shell-james-thread-6653-7831)) |
| `opened` | node | `cols`, `rows` (the pane's, or a shell's) | It's open: frames follow (a session's first is a snapshot) |
| `resumed` | node, or core on a claim | `epoch`, `screen` (bool, optional) | It goes on under this epoch ([Resume](#resume-james-thread-1018-6661-loupe-6653-6673)) |
| `away` | core to apps | | Its node is away ([Resume](#resume-james-thread-1018-6661-loupe-6653-6673)) |
| `closed` | node, or core to apps | `reason` | It's closed |
| `close` | either side, or core | `reason` | Close it |

**The relay** (`terminals.Relay`, in core's memory):

- A frame from an app goes to the node that was sent the terminal's `terminal.open`, and only if it
  comes from the app that opened it (its token: the only app with the key). A frame from a node goes
  to that app's streams, and only if that node holds the terminal. **Anything else is dropped:** an id
  the sender doesn't hold, an op that isn't its side's, or a frame that isn't well formed (ids are
  ASCII digits).
- **An app hears when it's gone.** A `term` or `term_ctl` from an app for a terminal core doesn't hold for
  it (closed, unknown, or another app's) is answered on that stream with `term_ctl {op: "closed", id,
  reason: "gone"}`. Before, the app typed into nothing and froze (ttyapp, thread 6653 [7831]). Only the
  app that sent it hears, and only that core holds no terminal by that id for it.
- Core passes on only the fields above. It never decodes `data`, keeps it, logs it or counts more than
  its length.
- **Core closes a terminal** when (idle, app gone and too long are for an agent's session only: a shell
  stays until it's closed, for its app to come back to, [below](#coming-back-to-a-shell-james-thread-6653-7831)):
  - **idle:** 15 minutes with no `term` or `term_ctl` either way. Both sides get `close {reason: "idle"}`. The node
    counts the same way. Not while the terminal is direct ([below](#direct-paths-james-thread-6216-6616-6650)):
    then only the node counts.
  - **node gone:** the node's stream drops and the node doesn't claim the terminal back within 60 s
    ([Resume](#resume-james-thread-1018-6661-loupe-6653-6673)). The apps get `closed {reason: "node gone"}`.
  - **app gone:** 30 s after the opening app's last stream closed (a phone's blip isn't). The node gets
    `close {reason: "app gone"}`.
  - **too long:** 8 hours after it opened, whatever happens. Both sides get `close {reason: "too long"}`.
    The node has the same limit. A shell has none (`SHELL_MAX_SECONDS`, James's pick in thread 6653 [7831]).
  - **no node took it:** 60 s without a node taking `terminal.open`.
  - **the node finished its job** without saying so (it refused, say): the apps get `closed` with its
    message.
  - **core restarted:** a terminal the last core had open waits for its node to claim it, as above, and
    closes as `core restarted` if it doesn't.
- On close, core records `closed_at`, the reason and the bytes each way, finishes the job, and drops
  the sealed key from it. It audits `terminal.closed` with who, machine, kind, target, seconds,
  `bytes_up` (app→node), `bytes_down` and the reason.

## Programs' status in a shell: OSC 7501 (boardsmith, #board-eng [7940])

A program in a shell the apps opened can say what it's doing with the [program status
protocol](https://www.superlogical.com/rex/docs/build/program-status) (OSC 7501, revision 0.4; Mitchell
Hashimoto's [post](https://mitchellh.com/writing/program-status-osc7501)), as Terraform waiting for an
apply's approval does here:

```text
ESC ] 7501 ; state=blocked:kind=permission:app=terraform:msg=QXBwbHkgMyB0byBhZGQsIDEgdG8gY2hhbmdlLCAwIHRvIGRlc3Ryb3k/ ESC \
```

- **Read off the output** as it comes from the shell's keeper (node/src/osc7501.rs), sequences split across
  reads included; other OSCs aren't kept. The node keeps the spec's records, one per `id`: each report
  replaces its record whole, `clear` removes it and everything under it, at most 256 (the least recently
  updated goes). A report breaking a limit (4096 bytes, `msg` 2048 decoded, `title` 192, …), with bad base64
  or a control character in its text, or an `id` outside the grammar, is dropped whole.
- **Needs you:** blocked, error and done records are raised as records
  `terminals/<term>/root` and `terminals/<term>/id/<id>` (kind `permission`, `question`, `auth` with
  blocked), titled with the program and the terminal's folder (`terraform in ~/infra`), its `msg` as the
  message, never markup. The node sends them to core under its machine, for whoever opened the terminal
  (node/src/needs.rs; [Needs you](needs-you.md)).
- **Lifetimes:** a new shell prompt (OSC 133 A) or the shell's exit drops working and blocked records; a
  full reset (RIS) drops every one; done and error stay until replaced or cleared; the terminal closing
  takes them all. The node's zsh and bash mark their prompts (zsh from the node's own `ZDOTDIR`, which hands
  yours back; bash from the node's `--rcfile`, which reads your profile first). A shell's records are kept across a node's restart (see [Needs
  you](needs-you.md)).
- **Feature detection:** `OSC 7501 ; ?` is answered `OSC 7501 ; ? ST` into the shell (the standard states
  and kinds). Nothing from a report is ever written back.
- An agent's session terminal is drawn from the node's screen of it, not its raw output: its session reports
  through Claude Code's hooks instead.

## Direct paths (James, thread 6216 [6616], [6650])

Through core, a keystroke crosses the internet four times before its echo shows: about 400 ms from James's
home. So once core has opened a terminal, its frames take the fastest path the app can reach. Core still
opens and closes every terminal, as above; only the frames move. The app picks the path itself:

1. **The same machine:** the node's direct listener on `127.0.0.1`.
2. **The same network:** the same listener, on one of the node's own addresses.
3. **Anywhere else:** iroh, which goes direct when the two networks allow and through a relay when they
   don't: ours, from core's list, which lets through only endpoints core has registered ([relays.md](relays.md)).

The app tries 1 first (it fails at once when no node listens there). Otherwise it tries 2 and 3 together,
and keeps whichever attaches first. While no direct path is attached, frames go through core as above.
That's only until iroh ships everywhere; then a terminal always has a path of its own, and the relay
through core goes.

**Why any path is safe.** The terminal's key is sealed to the machine, so only the app that opened it and
the node hold it, and every `term` frame is encrypted and authenticated with it. A path carries the same
frames, and each end proves it holds the key before anything flows. A stranger on the network, or a relay,
can't read a frame, write one or attach.

**What the node says it can be reached at.** With `opened`, the node adds `direct`:

```json
{"t": "term_ctl", "id": "term_7", "op": "opened", "cols": 80, "rows": 24,
 "direct": {"port": 7744, "addrs": ["192.168.1.20", "fd7a::1"], "iroh": "<node id>", "relay": "https://…"}}
```

- `port`: the node's direct listener, on every interface. It's on only while the node takes terminals
  (`node-allow.toml`), on `[terminals] direct_port` in its `agent.toml` (default 7744; 0 switches the
  listener off).
- **The listener and iroh are on or off on their own:** `[terminals] iroh = false` switches iroh off. With
  the listener off, or its port taken, `direct` carries only `iroh` and `relay`, with no `port` or `addrs`.
  With iroh off, it has no `iroh`. Core passes on whichever is there, and drops a `direct` with neither.
- `addrs`: up to 8 of the machine's own addresses: private IPv4, and IPv6 unique-local or global.
  Loopback isn't listed; the app always tries `127.0.0.1` first.
- `iroh`: the node's iroh node ID (its key is `~/.config/pointman/iroh.key`, made at first start), and
  `relay`: the relay it uses. Absent until the node has iroh.
- **`opened` never waits for iroh** (panels, 7347 [7522]): iroh can take a few seconds to find a relay on a
  node that's just started, or that only now takes terminals, while the shell opens in milliseconds. So
  `opened` says what's up then, and once iroh is up the node sends the lot again, in the same shape:
  `{"t": "term_ctl", "id": "term_7", "op": "direct", "direct": {"port": 7744, "addrs": […], "iroh": "<node
  id>", "relay": "https://…"}}`. The app takes it in place of `opened`'s and tries any path it hasn't got.
  Each open terminal's app hears it again when iroh's relay changes: one found after iroh counted as up
  (it waits 3 s at most for one), or another one later (ttyapp, 7347 [7581]).
- Core checks the shape (a port in 1–65535, at most 8 addresses of at most 64 characters each, an ID and
  a URL of at most 200) and passes it on to the app that opened the terminal. It drops anything else.

**Attaching** (the same on every path; JSON text messages, one per WebSocket message, or one per line on
an iroh stream):

1. Node: `{"t": "hello", "v": 1, "challenge": "<16 random bytes, base64>"}`.
2. App: `{"t": "term_attach", "id": "term_7", "challenge": "<16 random bytes>", "proof": "<base64>"}`.
   The proof is HMAC-SHA256 under the attach key of `"app" ‖ node's challenge ‖ id`.
3. Node, once the proof checks and the terminal is one it has open: `{"t": "term_attached", "id":
   "term_7", "proof": "<base64>"}`, HMAC-SHA256 of `"node" ‖ app's challenge ‖ id`. The app checks it.
   Anything else and the connection closes without a word.

The attach key is HKDF-SHA256 of the terminal's key, with no salt and info `"pointman-term-attach-v1"`,
32 bytes. It's never the key the frames are sealed with.

**Then** `term` and `term_ctl` frames go both ways on that path, exactly as on the stream: the same
sealed `data`, the same `seq` counts and nonces. The paths are one conversation: each side keeps one count
each way, whichever path a frame takes. Two paths can reorder frames and a dying one can lose some, so a
direct terminal adds two rules (ttyapp, thread 6653 [6662]):

- **In order.** A receiver takes the frame with `seq` last+1 at once, and holds any above it until the gap
  fills from another path. It drops a `seq` at or below the last. If a gap is still open after 2 s, it
  carries on past it. A resend should have filled it by then, so that only happens to a frame that's
  truly lost.
- **Nothing lost when a path drops.** On a direct path, each receiver says what it has with
  `{"t": "term_ack", "id": "term_7", "seq": n}`: the highest `seq` it has taken in order. It sends one at
  least every 200 ms while frames come, and never through core. A sender keeps every frame it sent on a
  direct path until it's acked. When that path drops, it sends the unacked ones again on the path it uses
  next (another direct one, or core), and the receiver drops the duplicates by `seq`.
  - Resending the same sealed frame reuses no nonce on new data.
  - At most 1 MiB or 1,024 frames go unacked. Past that, the sender takes the path for dead and drops it.
  - **Senders slow down first:** output waits while half of that window is unacked, so fast output (a
    `cat` of a big file) can't push a healthy path past the cap.
  - **A path whose acks stop moving for 5 s** while it has frames unacked counts as dead (ttydirect, 6653
    [6711]). That's 5 s since the last ack that took anything off, not the age of the oldest frame: a slow
    path that keeps acking is slow, not dead.
  - **A silent path is found:** the app pings each path every 5 s (WebSocket ping), and a path that hears
    nothing at all for 15 s, not a frame, an ack or a ping, is dropped. When a ninth attaches to a terminal,
    the oldest path that isn't the one in use goes.
  - **A terminal that ends drains first:** before the node says `closed`, what it sent direct and isn't acked
    yet goes again through core, so the end of the output (the last lines, an exit message) always arrives.
  - **A switch drains first:** when a path attaches, frames still queued for core go before new ones take the
    path, and the node keeps them for a resend too.

- **The node sends** on the path attached last. When that path drops, it sends through core again until
  the app attaches anew.
- **The app sends** on its attached path.
- **The node tells core** with `term_ctl {op: "direct", id, on}` when a path attaches (`on: true`) or its
  last one drops (`false`). Core passes it to the app, which can show it. (A `direct` control carries `on`,
  `direct`, or both; core checks `direct` as `opened`'s and drops a control with neither.) It comes through
  core, so it can arrive after the app has attached again. **The app never drops a path for it:** it goes by
  its own signals, which are a close, the ack stall and the cap (loupe, 6653 [6737]).
- **A gap skipped after 2 s is said.** The app shows "some output was lost" and makes the program redraw:
  a resize one row smaller, then back. A resize to the size it already has sends no SIGWINCH, so it would
  redraw nothing (ttyapp, 6653 [6751]).
- **While a terminal is direct,** core doesn't close it as idle: no frames reach core, and the node keeps
  its own 15 minutes. The node's `closed` then carries `bytes_up` and `bytes_down`, which core records as
  it does its own counts.
- **The listener:**
  - refuses a request with an `Origin` header, which only a browser sends, so no web page can reach it;
  - takes only attaches for terminals the node has open;
  - takes at most 8 connections per terminal and 64 in all;
  - closes a connection that hasn't attached within 5 s.
  - No TLS: the frames are sealed already, and a resize or close in the clear says nothing about the content.
  - Anyone on the network path can still forge the cleartext around the frames. So an ack above what was
    sent is ignored, and a frame that doesn't open drops that path, not the terminal.
- **iroh:** ALPN `pointman/term/1`, one bidirectional stream per terminal, carrying the same messages
  as the listener, one per line. The app opens the stream and writes one empty line first: in QUIC, the
  side that accepts a stream doesn't see it until something is written on it. The node ignores empty
  lines and says `hello` as on the listener (ttyapp, 6653 [6835]). The app's header says "direct" when
  iroh found a direct route, and "via relay" while it's relayed. The relays are ours, from core's list, and the
  app's endpoint is registered before it dials (relays.md).
- **iroh is reachable by anyone with the node's ID, before attaching,** through the relay or a forwarded
  port. So a stranger can't hold memory or slots there:
  - **Streams:** no unidirectional ones and no datagrams, at most 8 bidirectional streams a connection,
    and small receive windows (about 256 KiB a stream and 2 MiB a connection).
  - **Connections:** a cap on how many. A connection with no attached stream after 5 s is closed.
  - **Its own budget:** iroh's pre-attach slots aren't the listener's, so iroh can never crowd out the
    home network's path.
  - **No port opened on the router:** the portmapper (UPnP, PCP, NAT-PMP) is off.
  - **Shutdown:** the endpoint closes when the node stops, so apps see the drop at once.

**The apps** need the local network allowed: `NSAllowsLocalNetworking` for cleartext to the node's own
addresses, and on iOS `NSLocalNetworkUsageDescription`, since the first try asks the person once.

## Resume (James, thread 1018 [6661]; loupe, 6653 [6673])

Upgrading a node, or core, used to close every terminal on it: James had to open them again, with Face ID,
in a new shell. Now a terminal waits for its node, and the same shell carries on. This is the terminal
version of pane resume ([panes.md](panes.md)).

**While its node is away.** When a node's stream drops, its terminals wait `RESUME_SECONDS` (60) instead of
closing.

- **The apps** get `term_ctl {op: "away", id}`. They keep the view and the terminal's key, and show one
  line in the terminal while it waits.
- **Frames:** core drops an app's frames for a terminal that's away; the app sends none meanwhile.
- **Core's own restart:** a terminal it had open waits the same way. Core reloads the records still
  open and holds them for their nodes to claim.
- **Nobody claims it in 60 s:** it closes as today, `closed {reason: "node gone"}` (or `"core
  restarted"`). It also closes then if its node is back and doesn't claim it within 5 s of its hello.

**Only for a core that takes them back:** core's `welcome` says `term_resume: 60`. A node keeps its shells
through a drop only when it says so, and closes them at once otherwise.

**The node keeps its shells.** A shell's PTY is held by a keeper of its own, which outlives the node, as
a run's keeper does (run-keep). An agent's resident session has a keeper of its own too (sessions.rs), and
survives the same way. The node started next adopts the keepers it finds.

- **Started with posix_spawn, never fork()** (loupe, thread 9175 [9191]). A fork() from the node, which has
  many threads, runs libSystem's fork handlers in the child, and one aborted there when another thread was
  in a once-init. So a keeper (a shell's or a run's) makes its own session first thing (`setsid`), and the
  node starts it with no `pre_exec`, which std does with posix_spawn.

- **The keeper is the one place the key and epoch live** while the node is gone, in its memory and never
  on disk. Nothing the node saves holds the key, sealed or not: the machine's key is a plain file that any
  process of the same user can read. The keeper also holds up to 1 MiB of output the node hasn't
  confirmed it received. A machine that restarts loses its shells anyway.
- **It moves the epoch on:** the node asks the keeper for the next epoch, and the keeper answers with its
  own count plus one, kept before it answers. Two nodes, or one that crashed, can never get the same
  epoch twice.
- **Only the node may talk to it.** Agents run as the same user (review B2), so a socket's permissions
  aren't enough. The keeper checks who connected before it answers:
  - on macOS, the peer's audit token (`LOCAL_PEERTOKEN`): its code must have a valid signature that meets
    the node's designated requirement;
  - on Linux, `SO_PEERCRED`: the same uid, and an executable that's the file at the path the node runs
    from (`--node-exe`: `~/.local/bin/pointman-node`, or the nixos profile's), looked up when the peer
    connects.

  Any other connection is refused. It never replaces the node. Only the node's `run` speaks to keepers:
  no command hands a keeper's input or output to whoever runs it. The keeper's socket is in a 0700 folder,
  and a keeper whose socket name is already taken fails to start rather than trusting what's there. The
  node checks the keeper the same way when it starts one.
- **Through an update** (shipwright's review, 6653 [7007]). The installers move a new file in, and a nixos
  profile points at a new store path, so the new node is never the file the keeper started from:
  - on Linux, the keeper looks at the node's path as it is now, so the new node passes; the new node
    adopting a keeper asks only that it's the same user, since a keeper someone else put there learns
    nothing (the key comes from it, so the app's frames don't open under its key and none reach it);
  - on macOS, the next version signed by the same team meets the keeper's requirement. The new node
    adopting a keeper also asks only that it's the same user, as on Linux: the keeper runs on from the file
    it started from, which the update replaced, so its code no longer checks against its file ("the code on
    disk does not match what is running", term_36 at the 05:24 update on 11 Oct; ttyapp, 6653 [7832]). A
    node signed ad hoc (sign-macos.sh's fallback, no team) can't be known by its next version, so it doesn't
    keep terminals:
    they close when it stops or loses core, their keepers hung up, as before resume, and it logs why. Debug
    builds keep them, for the tests.
- **A terminal the node doesn't carry on is hung up,** its keeper with it, rather than left for 120 s.
- **While a terminal is away, the node takes no app frames for it.** An adopted terminal starts in its next
  epoch, never its last, so nothing from before can be replayed into it.
- **On adopting, the node checks again** that the device that opened it is still trusted, and closes it
  otherwise.

**Claiming.** Straight after its hello, with the panes' `resume`, the node sends:

```json
{"t": "term_ctl", "op": "resume", "terminals": [{"id": "term_7", "epoch": 1}]}
```

- Core takes each terminal that's open and waiting for that node's machine, under a token bound to that
  machine. It binds the terminal to the new connection and tells the apps `term_ctl {op: "resumed", id,
  epoch}`.
- Any other terminal gets `close` back, reason `not held`. The node closes it and its keeper.
- Waiting terminals of that machine that the node didn't name close then, as `node gone`.

**A fresh key each time.** A node that resumes must never send again under the key it sent with before
from `seq` 0: with ChaCha20-Poly1305, a reused nonce gives the contents away.

- So each resume starts a new **epoch**, one more than the last, and both sides seal with that epoch's
  key from then on, counting `seq` from 0 each way.
- Epoch 0 is the terminal's key itself. Epoch *n* is HKDF-SHA256 of it, with no salt and info
  `"pointman-term-epoch-v1"` followed by *n* as a big-endian u32, 32 bytes.
- The keeper keeps the epoch, so a node restarted twice goes on from where it was.
- A direct path's attach key comes from the epoch's key in the same way ([Direct
  paths](#direct-paths-james-thread-6216-6616-6650)).
- **The node, after `resumed`:** it sends what the keeper buffered while it was away, then carries on.
- **The app, after `resumed`:** it switches to the epoch's key, starts its counts again and re-attaches
  any direct path. A frame sealed under the old epoch is dropped.

**Who may claim:** only a node on a token bound to the terminal's machine, as for opening. The key never
passes through core, and core still sees no content.

## Coming back to a shell (James, thread 6653 [7831])

A shell used to close 30 s after its app left, so coming back to it always meant a new one. Now it stays
open while no app looks, until it's closed, and its app comes back to the same shell with its screen.

**It stays.** Core doesn't close a shell when its app goes, when it's idle, or after 8 hours
(`SHELL_MAX_SECONDS` is `None`: James picked "until I close it"; a cap would go there). The node keeps it
the same way, with no idle close. An agent's session terminal still closes as before: the session lives on in
its own keeper, and a new terminal opens on it. A shell closes when:

- the shell exits, or a side says `close`;
- its node is gone and doesn't claim it back ([Resume](#resume-james-thread-1018-6661-loupe-6653-6673));
- **another of the person's devices closes it:** `DELETE /v1/workspaces/{ws}/terminals/{id}` (owners, from a
  device's app, their own terminals only; 404 otherwise). The node gets `close` and its app gets `closed`,
  reason `closed from another device` (or `closed in the app` from its own app);
- **its app is signed out** (`DELETE /v1/apps/{app}`): only that app held its key, so nothing could come
  back to it. Reason `app signed out`.

Apps know a core does this from `welcome`: `"keeps_shells": true`. Without it, an app keeps today's rule,
and takes a terminal it left for over 25 s as closed.

**Which are open.** `GET /v1/workspaces/{ws}/terminals?open=1` lists the caller's terminals open now in the
workspace, oldest first, from all of their devices: `[TerminalOut]`, each with `device: {id, name, current}`
(the device whose app opened it; `id` null for an app that registered no device key, and `device` null once
that app is gone). `current` is true for the app asking, the only one holding the key. Owners only, through
a device's app; `open=1` is required.

```json
GET /v1/workspaces/ws_1/terminals?open=1
→ 200 [{"id": "term_7", "machine": "studio", "kind": "shell", "handle": null, "folder": "~/Documents",
        "opened_at": "2026-10-11T07:00:00.000Z", "device": {"id": "dev_3", "name": "James's iPhone", "current": true}}]
```

**Reattaching.** An app that comes back (a relaunch, a wake, a new view of a terminal it left) reattaches
each of its open terminals whose key it kept (in its Keychain):

1. App: `{"t": "term_ctl", "id": "term_7", "op": "reattach"}` on its stream.
2. Core passes it to the node when the terminal is open and this app's token opened it. Otherwise the app
   hears `closed {reason: "gone"}`, and forgets the terminal and its key.
3. Node: moves the terminal to its next epoch, as a resume does (new counts both ways, direct paths dropped),
   and says `{"t": "term_ctl", "id": "term_7", "op": "resumed", "epoch": 4, "screen": true}`. Core checks the
   epoch (1 to 2³²−1, above the terminal's last) and passes it to the app, with `screen`.
4. Node, straight after: **the redraw**, as the first frames of the new epoch. A shell's is its vt100 screen
   (text, colours, cursor, the alternate screen and modes); a session's is a fresh snapshot, as at `opened`.
5. App: on `resumed` it resets its emulator, switches to the epoch's key, starts its counts again, and
   re-attaches any direct path. The redraw then fills the screen. A frame under an older epoch is dropped.

- **While its node is away** core holds a reattach: the app hears `away`, and once the node claims the
  terminal (and the app hears that claim's `resumed`), core passes the reattach on, so a second `resumed`
  and the redraw follow.
- **Only the opener's app may reattach,** since only it holds the key. A reattach from any other app is
  answered `gone`, and the terminal carries on untouched.
- **A forged one gives nothing away:** core never has the key, and the node only rotates the epoch, so the
  most a reattach could do is make the real app reattach too.
- **The same pane opened again.** A layout pane's shell (`pane_ref`, [agent-terminals.md](agent-terminals.md))
  that's open on another of the person's devices is still 409. Opened again from the same app, its view had
  frozen: core closes the old one first (its node gets `close`, reason `opened again`) and opens the new.

## Devices

Only a **device's own app** answers questions and opens terminals: its token is marked as a device's
(`tokens.paired_at`). The admin token in a Mac's `agent.toml` is a person's token too, and agents
running there can read it (review B2), so being a person's app isn't enough.

- **Pairing passes it on:** a pairing code (`POST /v1/me/pairings`) asked for by a device pairs a
  device (`POST /v1/pair`). A code asked for by any other token pairs an ordinary app, so a token made
  over the API can't pair its way to being a device. `app.paired` is audited with `device`.
- **The first device** is marked where core runs, never over the API:
  `pointman token device <name>` (with `--data` or inside core's container; `pointman token list`
  shows the names). It's the root of trust, and anyone holding a person's token can make one with the
  same name, so a name more than one app token has is refused. Each match is listed with who, when it
  was made and last used, and whether pairing made it, and you pick one with `pointman token device
  app_<id>`. From then on it pairs the others.
- `GET /v1/apps` and `GET /v1/me` say which apps are devices (`device`).
- This is a stopgap. Anything that can run commands where core runs can still mark a device, and
  that's what device-signed requests (MB-269) fix.

## Signed by a device (MB-269; core's part MB-272)

The plan is [terminals-signing.md](terminals-signing.md). Core's part: device keys, and checking and
passing on signatures. The node's check is the one that counts (MB-273), and the apps sign (MB-271, MB-274).

**Device keys.** Each app makes a P-256 key in its Secure Enclave that signs with no prompt while the
device is unlocked (N3), and registers the public half:

- `POST /v1/me/devices {name, key}` → `DeviceOut {id: "dev_3", name, key, fingerprint, created_at,
  current, state, approved_by, roots_on}`: 201, or 200 for a key already registered (the same device).
- `key` is base64 of the 65-byte X9.63 point (`04‖X‖Y`, CryptoKit's `x963Representation`), checked to be
  on P-256. `fingerprint` is the first 16 hex characters (uppercase) of SHA-256 over those 65 bytes, as
  `XXXX-XXXX-XXXX-XXXX`.
- `GET /v1/me/devices` lists yours. `DELETE /v1/me/devices/{id}` forgets one here, and whatever it let in
  leaves with it; nodes that pinned it keep it until it's unpinned there.
- Only a device's app (above) registers or removes one. Both are audited (`device.added`,
  `device.removed`), and a person has at most 20.
- **Nodes:** `GET /v1/node/devices` → `{ws: "ws_1", devices: [{fingerprint, key, name, handle, state,
  approved_by, roots_on}]}`, the workspace owners' devices. `pointman devices add <fingerprint>` pins the
  one the person names on the machine. Core can't pin one.

**Signed requests.** `POST …/terminals` and `POST …/questions/{id}/answer` take
`signed: {device, payload, signature}`:

- `payload` is JSON with sorted keys and no spaces. `signature` is ECDSA P-256 over SHA-256 of
  `"pointman-sig-v1\n" + payload`, as base64 of the raw `r‖s` (64 bytes).
- Every payload has `ws` (`"ws_1"`), `machine`, `ts` (unix seconds) and `nonce` (32 hex characters).
- **An open** adds `op: "terminal.open"`, `kind`, `handle` (no @),
  `folder` (null for a session, or when not given), `open_id` and `sealed_key_sha256` (SHA-256 of the
  92 decoded bytes, lowercase hex). Its body carries the same `open_id` (16 to 64 of `[A-Za-z0-9_-]`).
- **An answer** adds `op: "session.answer"`, `question` (`"q_12"`), `pane` and `key`. A question's
  `machine` and `pane` are in QuestionOut, for this.
- **Core checks before relaying:** the device must be one of the caller's, the signature must verify,
  every field must be what the request asks, `ts` must be within 60 s and `nonce` well formed. Anything
  else is 400 with why. Core doesn't remember nonces; the node does, for 10 minutes.
- **Passed on unchanged:** `terminal.open` gets `open_id` and `signed`, `session.answer` gets `signed`,
  and the audit names the device. An unsigned request still goes through: the node decides, with
  `require_signed`.
- **Keys go sealed:** for a terminal opened with a valid signature, core drops an app's plaintext
  `term_ctl keys`. Keys, resize and close then ride inside its `term` frames: a tag byte `0x00` before
  keystrokes, `0x01` before a control's JSON. Core keeps relaying plaintext `resize` and `close`, which
  are harmless, and unsigned terminals keep plaintext `keys` until the apps sign (MB-274).

**One check per device: joins and leaves** (terminals-signing.md, "One check per device", N2). A device is
checked once, when it joins; after that every machine trusts it:

- **Roots:** a node's heartbeat may carry `info.devices`, the fingerprints it has pinned. Core keeps the last
  list for the machine its token speaks for (a heartbeat without the key, from the other node on the same
  token, leaves it), and `GET …/machines` gives each machine's `devices` (empty when it pins none or doesn't
  say).
- **Each device's state** in `GET /v1/me/devices` (and `GET /v1/node/devices`): `root` when a machine of one
  of your workspaces pinned it (`roots_on` names them), else `joined` when a device let it in
  (`approved_by` is its fingerprint), else `waiting`. A change, a machine's list included, is a
  `device.updated` event for its person (its subject the device; `GET /v1/me/devices` has it as it is).
- `POST /v1/me/devices/{id}/join {signed}` lets a device of yours with no join yet in: a waiting one, or a
  root on some machines that was never let in (so two roots may let each other in, and either can be a new
  machine's root). The payload is `{op: "device.join", ws, device, key, name, ts, nonce}` with no
  `machine`: `device` and `key` are its fingerprint and registered key. The signer must be another of your
  devices that's in, a root on one of that workspace's machines or joined there (else 403), and you an
  owner of `ws`. Core checks it as a signed request above, takes its nonce once (a replay is 400), then
  keeps the envelope (`join_signed`), its signer (`approved_by`) and when, and audits `device.joined`. A
  device that has joined already is 409. The answer is the device; `state` stays `root` for one pinned
  anywhere, and `approved_by` says it has a join.
- **A key replaced:** a join whose signer is on the same sign-in as the device it lets in (the same
  `token_id`) is an app replacing its key (one that asked for Face ID; thread 8284 [8342]). The new record
  takes the old one's own layouts (never at a lower version), `share_panes` and kind, and the old one gets
  `replaced_by`, so pane addresses and per-device settings (`pane_agents.devices_of`) name the new one as
  they named the old. The old record stays, unused; forgetting it takes the new one out, since its join hangs
  from it. Audited as `device.joined` with `replaces`.
- `POST /v1/me/devices/{id}/leave {signed}`, with `{op: "device.leave", ws, device, ts, nonce}`, signed by any
  of your devices that's in, the one leaving too, takes its join out and every join hanging from it (audited
  `device.left`, with the fingerprints that left). A root stays one until it's unpinned on its machine
  (`pointman devices remove`); a leave with nothing to take out is 409.
- **Nodes:** `GET /v1/node/devices/{fingerprint}/chain` → `{chain: [{device, key, name, join}]}`: the
  device's join first (`join` is its `signed` envelope, as kept), then its approver's, and so on, ending at
  a join signed by one of the calling node's machine's roots. 404 when the device isn't in, its joins
  aren't for the node's workspace, or no chain of at most 8 links (no device twice) ends there. The
  workspace owners' devices only. The node checks every link's signature itself (N1).

## Safety

- **Owners only, from a device:** answering and opening are refused (403) for anyone but the
  workspace's owners, through a device's app: other people, other tokens, agents and nodes alike.
- **Machines are their workspace's:** a machine belongs to the workspace of the node token bound to it
  (or that sent its key). `GET …/machines` lists the workspace's machines only, approving or rejecting
  another's is 404, and a terminal or answer needs a node of the workspace.
- **Per machine, at the node:** the node takes `terminal.open` or doesn't (its `--kinds`); one that does opens
  both kinds (James, thread 649 [12181]).
- **A device that's in** signs the open: pinned on the machine, or let in by one that is (N3; terminals-signing.md).
- **Core never sees content:** the key is sealed to the machine, frames are encrypted end to end, and
  core keeps no frame, logs none, and checks none beyond its shape.
- **The audit** (`GET /v1/workspaces/{ws}/audit`) has `terminal.opened`, `terminal.closed` and
  `question.answered`, never content.

## Where it is

| | |
|---|---|
| `server/terminals.py` | Questions (ask, gone, answer, a failed answer), opening and closing a terminal's record, the Relay (reattach, `gone` answers) and its sweep (shells stay) |
| `server/v1/terminals.py` | The routes: `/v1/node/questions`, `…/questions/{id}`, `…/questions/{id}/answer`, `…/terminals` (open, list `?open=1`), `…/terminals/{id}` (close) |
| `server/stream.py` | `term` and `term_ctl` from apps and nodes go to the Relay; a node's stream dropping, an app's coming and going |
| `server/pg.py` | The `questions` table with its `question.updated` trigger, and `terminals` |
| `server/pairing.py` | Device tokens: pairing passes it on, `mark_device` where core runs |
| `tests/test_terminals.py` | Cards and answers, the checks, the relay's rules, every way a terminal closes, and each of the review's fixes |
