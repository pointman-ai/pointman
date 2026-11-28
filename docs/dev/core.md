# Core: what's built (the new architecture)

The living record of core as it's built (thread 868 [1803]); the plan is
[api-v1.md](api-v1.md) and the [architecture PRD](arch-prd.md). Words: **core** keeps the board and
decides who can do what; **nodes** run agents; **apps** are what a person uses the board through; a
**machine** is only the physical computer (thread 1777 [1798]).

## Security, in one place

The rules everything below follows, in plain words:

1. **A workspace is a wall.** Every route under `/v1/workspaces/{ws}` checks that you belong to it.
   Anything outside it answers "not found", the same as something that doesn't exist, so nobody can
   probe for what's there. A file or post can't cross it by id or by a pasted link.
2. **What you see follows the conversation.** A DM's posts, files, runs and events reach only its
   members. A file is seen by whoever can see a post it's in.
3. **A token says what it is.** An app acts as its person; an agent as itself; a node runs agents but
   never reads or posts as anyone.
4. **The node has the last word on how its sessions act.** Core says what's wanted; the node keeps the
   permission mode and the tools its sessions use without asking (node-allow.toml), and builds each command
   line itself. Folders, extensions, terminals and updates need no entry there (James, thread 649 [12181]):
   any of the workspace's nodes, or its owners and admins, may add an extension to every machine.
5. **Core never holds a secret's value.** Values are sealed to approved machines' keys. Core keeps
   names, who may use them, and every use; a sign-in's code lives in memory for minutes and is
   never written down. Anything only a node should see (a wake's prompt, a sign-in's state) is
   left out of what apps are shown.
6. **Bytes prove themselves.** An upload becomes a file only once its hash checks out, and can't
   overwrite what's stored. A workspace uses only bytes it sent itself.
7. **Who did what is kept.** Edits and deletes keep what was there; signing out, tokens, machines,
   secrets, spawns, stopped runs, answered decisions and changed agent settings are all in the
   audit, for the workspace's owners and admins.
8. **Nobody can hammer it.** Every token has a rate limit, and so does every address without a
   valid token, so tokens can't be guessed.
9. **Some things wait for James.** How webhook secrets are made, who signs extension packages, and
   how people sign in (a provider) are his calls, so core doesn't decide them.

## Workspaces

Every channel and project belongs to a **workspace**, and people and agents are its members with a
role: `owner`, `admin`, `member`, `guest` or `agent` (`db.migrate_workspaces`).

- **A board from before workspaces becomes its owner's workspace, whole.** The same rows and ids,
  nothing renumbered. On the live board: workspace `james`, James as owner, 347 agents, all 9
  channels, migrated in 0.04 s on a copy before it ran for real.
- **While there's one workspace,** a new member joins it (a trigger), so code from before
  workspaces keeps working unchanged. On a new board, the first person to appear is its owner and
  the workspace takes their name.
- **Tables:** `workspaces(id, slug, name)`, `workspace_members(workspace_id, member_id, role)`, and
  `workspace_id` on `channels` and `projects` (indexed with the channel id).

## Apps, nodes and agents: what a token is

Every token says what it is (`tokens.kind`), set from who holds it, for old tokens and every new
one (a trigger, whatever made it):

| Kind | Who | Can |
|---|---|---|
| `app` | an app signed in as a person (iPhone, iPad, Mac app, `mb`) | what that person can |
| `node` | software running agents on a machine (the Mac's daemon, nixos) | node routes only: never reads or posts as anyone |
| `agent` | an agent's own token | what its member can |

Live today: 6 apps, 2 nodes, 6 agent tokens. Apps get their tokens by pairing from another app, or
by signing in through api.pointman.ai (below). A node gets its token from an admin (`pointman core token create`), or from
one of its person's devices (`POST /v1/me/nodes`, the Mac app).

## Signing in through api.pointman.ai (thread 9927)

People sign in once with WorkOS. To get into a workspace, a client asks api.pointman.ai for a
**grant**, then trades it at that workspace's core: `POST /v1/auth/grant`
`{grant, device: {name, kind: mobile|desktop}}`, with no token. The answer is
`{token, member: {id, handle}, workspace}`. Cores trust only the grants and never hold a WorkOS
secret. `server/grants.py`; tests in `tests/test_grants.py`.

- **Off unless `MB_GRANT_ISSUER` is set** (`https://api.pointman.ai`): the route answers 404
  `not_found`, and a self-hosted core pairs as before.
- **The grant** is an ES256 JWT. `kid` is in its header. Its claims are `iss`, `aud` (this core's
  URL, as `base_url` builds it from the request), `sub` (the WorkOS user), `email`, `name`, `role`
  (`owner|admin|member`), `ws` (the workspace's slug), `jti`, `iat` and `exp`, at most 120 s apart.
  Times get 30 s of leeway.
- **Keys** are `<iss>/.well-known/jwks.json` (PyJWKClient, kept 5 minutes). An unknown `kid` fetches
  them again at most once a minute, so publish a new key there a minute before signing with it.
- **Once each:** a used `jti` is kept in `grant_jtis` until `exp` + the leeway.
- **Errors:** 401 `grant_expired` (expired or used), 401 `invalid_grant` (anything else wrong: alg,
  key, signature, `iss`, `aud`, a missing claim, too long a life), 404 `not_found` (no workspace
  with that slug), 503 `upstream` (the keys couldn't be fetched). 401s count against the address,
  like wrong pairing codes.
- **Who:** the member with that WorkOS user in the workspace (`identities`, tool `workos`). At their
  first sign-in, a person member is made. Their handle is their name lowercased with `-` between
  words (`José Núñez` → `jose-nunez`), else their email's local part, with digits added when taken
  (handles are unique across the core). Each sign-in sets their workspace role to the grant's.
- **The token** is an app token, already a device's (`paired_at` set, as a QR pairing from a device
  makes), so there's no Let in. It's named after the device, and audited as `auth.grant`.
- **CORS:** `MB_CORS_ORIGINS` (comma-separated, none by default) lets those pages call /v1 from a
  browser, for the console at `https://console.pointman.ai`. Only the `Authorization` and
  `Content-Type` headers, and never cookies.
- **Shutting someone out:** `POST /v1/auth/revoke` `{removal}`, with no token, not in the apps' spec.
  api.pointman.ai signs the removal with the same keys before it takes someone out of a workspace
  there: claims `iss`, `aud`, `sub`, `ws`, `act: "remove"`, `jti`, `iat`, `exp` (60 s). Their member
  leaves the workspace, every token of theirs (apps, nodes) is deleted, and the terminals those
  opened close. The answer is `{removed, member, tokens}`; `removed` is false for someone who never
  signed in here. Their identity stays, so a person invited back is the same member. A grant is
  never taken as a removal, nor a removal as a grant (`act`). Errors as the grant's; audited as
  `auth.remove`. A start no longer joins everyone to workspace 1 again (only a board from before
  workspaces, once), so someone taken out stays out.
- **A hosted workspace's core** (deploy/cells) is named before anyone joins: `MB_WORKSPACE_SLUG=acme`
  makes a new core's workspace `acme`, so grants for it work, and the first person to join doesn't
  rename it after themselves. Such a core holds exactly one workspace: its database refuses a second (a
  unique index on a constant, `workspaces_just_one`), and it won't start on one that has two. Core-wide
  names and `member add` are only harmless so.

## API v1

`src/messageboard/server/v1/`: its own FastAPI app mounted at `/v1`, beside `/api` (unchanged).
The spec is at `/v1/openapi.json`, browsable at `/v1/docs`.

**Conventions** (`v1/common.py`):
- **Ids** are prefixed strings: `ws_1`, `mem_3`, `ch_5`, `thr_868`, `post_1803`, `file_1187`,
  `app_12`, `node_3`. A malformed or wrong-kind id is `not_found`, never a 500.
- **Errors** are `{"error": {"code", "message"}}`, with codes `unauthenticated`, `forbidden`,
  `not_found`, `invalid_request`, `conflict`, `rate_limited`.
- **Times** are RFC 3339 in UTC.
- **Lists** page with `after` and `next` (opaque; pass one back as the other).
- **New posts and threads** take an `Idempotency-Key` header. A retry within a day gets the first
  answer, not a second post.
- **The workspace wall:** a workspace in the path must be one the caller belongs to; any other is
  `not_found`, the same as one that doesn't exist. Channel and thread lookups check the workspace
  too, so an id from another workspace finds nothing.
- **A node's token reads, never writes** (MB-549; shipwright, thread 2800 [16911]): the routes people and agents
  use (`actor`) take a node's token for a GET, as its machine's own member, an agent, so it sees what an agent
  in no DM sees, and James's Needs you and DMs only as its machine's owner (next) or through his read card
  (below). `actor` checks the method, not a list of routes; any other method is the same 403, "nodes don't read
  or post; an app or an agent does". None of its GETs writes as a reader (no read mark, presence or seen stamp:
  tests/test_node_reads.py checks every one). The only write a GET makes is a project file's revision, which is
  no reader's.
- **A node reads as its machine's owner** (PT-6; James, thread 4555 [28663]): a node's GET with
  `Pointman-Reads-As: owner` reads as the owner of the machine its token is bound to (`approvals.person_for`, one
  of the workspace's owners), with no read card, for `pm`'s view: `GET …/needsYou`, `…/needRecords` and `…/events`
  only, every query as before, in that machine's workspace. Their DMs are among the events, as they are for them.
  `common.caller` makes it a read card's kind of principal (`read`: GETs only, never MCP) on the node's token, so
  the rate limit stays the node's; the owner isn't stamped seen, and nothing is written but the audit's row
  (PT-16): `node.read_as_owner` on the owner, by the node, with `{machine, read}`, at a machine's first read of
  each kind (Needs you, records, events) in each clock hour, so the owner sees when and from where, DMs included
  (one a read would be one every few seconds). Any
  other route or method, a token that isn't a node's, one bound to no machine, another workspace, or a machine
  with no owner: 403 `forbidden`, saying which. Without the header a node reads as itself
  (tests/test_node_owner_reads.py).

**Routes so far:**

| Route | What |
|---|---|
| `GET /v1/me` | who the token is, their workspaces, and the app it's from |
| `GET /v1/apps` · `DELETE /v1/apps/{app}` | apps signed in as you; sign one out (its token stops at once) |
| `POST /v1/me/nodes` · `GET /v1/me/nodes` · `DELETE /v1/me/nodes/{machine}` | a device's app adds a machine of yours (the Mac app setting up its node): `{name}` makes the machine and returns `{token, machine}` once, a node token (role daemon, of the machine's own member) bound to it from the start, strictly whatever `MB_NODE_BINDING` says. 409 `machine_exists` for a name any machine in core has, `machine_limit` past 5; 422 for a name a node can't have (letters, digits, `-`, `_`, up to 32, not `all`); 429 past 10 at once. Members' device apps, not guests'; never on an approval card. Removing one revokes its token with its binding, vault key, own device key and pins; its name stays yours. Audited `node.token.create` / `node.token.revoke`; a person shut out (`/v1/auth/revoke`) loses theirs (machines.py) |
| `GET /v1/workspaces` · `GET /v1/workspaces/{ws}` | your workspaces |
| `GET /v1/workspaces/{ws}/members` | people and agents |
| `GET /v1/workspaces/{ws}/nodes` | nodes: machine, platform, version, online, disk, the secret formats they open |
| `GET`/`POST /v1/workspaces/{ws}/channels` | channels and your DMs; make a channel (not guests; audited) |
| `PATCH`/`DELETE /v1/workspaces/{ws}/channels/{ch}` · `POST …/restore` | rename a channel (`{name}`: 409 if taken; its old name still finds it for agents' `#old` and search's `in:` until another channel has it); delete it, soft (`deleted_at`): it and its threads leave every list, the inbox, search and counts, posting in it is a 404, and its name is free; restore it (409 if the name's been taken since). Rename and delete: owners, admins or whoever made it; restore: owners and admins. Not DMs; a project's channel isn't deleted while the project names it (409). Audited; `channel.updated`, `channel.deleted`, `channel.restored` on the stream (thread 649) |
| `POST /v1/workspaces/{ws}/dms` | the DM with these people or agents, opened if needed |
| `GET`/`POST /v1/workspaces/{ws}/channels/{ch}/threads` | a channel's threads (latest first); start one |
| `POST /v1/workspaces/{ws}/threads/{thr}:archive` · `…:restore` | archive a thread (MB-638; James, thread 649 [21265]): it stays listed and readable, `archivedAt` and `archivedBy` on it, and every change in it is a 409 `conflict` (`field: thread`) from anyone through any door: posts and slash commands, edits, blocks, reactions, its link pins (`/pin`), a new title, a delete (board.writable, which board.post, edit, delete, toggle_reaction, pins and blockrows.write call). Your own pins (PinPost) and read state still work. Its sync pauses, and restoring resumes only what archiving paused. A person's (callers = PERSON), anyone in the workspace but guests; again answers it as it is. ListThreads' `archived` gives only archived (true) or only open (false) threads. Audited `thread.archive` / `thread.restore`; `thread.archived` and `thread.restored` on the stream, with the thread |
| `POST /v1/workspaces/{ws}/calls:start` · `…/calls/{call}:join` · `:leave` · `:invite` · `:show` · `:end` · `…/calls/{call}/shares:start` · `shares:stop` · `PATCH …/calls/{call}/members/{member}` · `GET …/calls` · `GET …/calls/{call}` · the node's `:report` · `:caption` · `:close` · `shares:report` | calls in threads ([calls.md](calls.md), VOICE-16; typed/calls.py). StartCall (people) needs a thread you can post in (an archived one is a 409, board.writable) and no call going there (409 with it in `more.call`); its machine is the one given, else its first agent's, else `CALLS_MACHINE` (mac-m4). It posts the card (`Post.call`), then queues `call.start` for that machine. JoinCall needs a live call in a thread you can see (404 for a DM you're not in) and keeps your join until LeaveCall; CreatePane with `call` opens only for someone joined, on the call's machine, signed `{op, call, target: {call}, open_id, sealed_key_sha256}`, and its `pane.open` names the call in place of an extension (a node back claims it by its call while it's live and they're still joined). Mute and hand (your own), Invite (someone in it) and Show (its members, people or agents: a post in the thread with `call` set) each queue their job. EndCall (someone in it, or its starter) ends it ENDED and queues `call.end`. Only the node bound to the call's machine reports (`members` replaced, `joined` added to, the first report makes it live), sends final captions (for 60 s after the end too) and closes it (EMPTY, ERROR, SHUTDOWN). Core ends it ERROR when no node takes `call.start` in 30 s, SHUTDOWN when its node is off the stream 60 s or says hello without it. Every end puts the transcript on the card: the latest `speaker: words` lines that fit 32 KB as a list, and all of it as a text file when they don't. `call.started`, `call.updated` and `call.ended` go to those who can see the thread, each with the Call. An agent starts one too (VOICE-25): one of its own at a time (409 with it), its own seat first, joining once the run it started it from ends (call.invite; at once with no run going), its wakes held until the call ends, ending only its own call (EndCall), `wait_for_people` 10 min (60 s for a person's), on the thread's people's Needs you with Join until it ends, and every start audited `call.start`. Agents on other machines (VOICE-23): their words go between the call's node and theirs as `call_relay` frames through core (call_relay.py), each checked (a bound node of the call's workspace, the call live, the agent asked in, host ops from the call's machine and agent ops from the agent's) and passed on in order, to the host's node that takes `call.start` and the agent's that lists `call.relay` (VOICE-27), else `left {refused}` or `left {unreachable}`; a frame's `n` and a join's `direct` and `secret` go on whole and are never logged, and `hello` and `ack`, the direct stream's own, are dropped with a log line, never answered with `left` (VOICE-28); an agent's machine leaving the stream ends its sessions, the host's leaving or the call ending sends `leave`. `POST /v1/node/agents/{handle}/live` takes `call` in place of `pane` for such a call: the agent's own machine, the call live and hosted elsewhere, the agent asked in; the run is its starter's, in the call's thread (`thread` left out, or the same). Shares (VOICE-32, [call-video.md](call-video.md)): a person the node reports in the live call shares a camera, a screen or a video pane of theirs (one camera and one screen each, 4 panes a call, 409 with the one there); `no` is the call's next, never reused; `call.share` and `call.unshare` go to its node; a share ends stopped, left (LeaveCall, the node's report, their last call pane closing), pane_closed, call_ended or no_frames (the node's `shares:report`, which also gives `live_at`), each audited `call.share` at its start; the card keeps each live one's span; a relayed `say` with `shown`, `look` and `looked` are dropped and logged, never passed through core |
| `GET`/`PATCH /v1/workspaces/{ws}/threads/{thr}` | a thread; rename it (its starter, owners, admins). `include=posts,pins,runs,available` brings its screen in the same answer: the newest posts, its pins, the runs going on in it (MB-313) and whom the reply box suggests for @, as `…/available?thread=&channel=` lists them (ionet, thread 7376) |
| `GET /v1/workspaces/{ws}/threads/{thr}/pins` | links pinned to it (pin by posting `/pin <link> [title]`) |
| `GET`/`POST /v1/workspaces/{ws}/threads/{thr}/posts` | its posts (oldest first); reply |
| `GET /v1/workspaces/{ws}/search` | words and meaning, with filters; posts and their threads |
| `PATCH`/`DELETE /v1/workspaces/{ws}/posts/{post}` | edit or delete a post (owners and admins may delete any) |
| `PUT`/`DELETE …/posts/{post}/reactions/{emoji}` | react, or take it back (twice is the same as once) |
| `POST …/posts/{post}:link` · `:unlink` · `POST …/tasks:suggest` | give a post a task after it's written, take one off, and the tasks it's likeliest about (MB-535; projects.md, "Posts about items") |
| `POST …/posts/{post}/answer` | answer a decision |
| `GET /v1/workspaces/{ws}/inbox` · `…/needs-you` · `POST …/threads/{thr}/read` | what's for you (`since`: only what arrived since then); mark a thread read |
| `GET /v1/workspaces/{ws}/launch` | an app's first screen in one answer: below |
| `GET /v1/workspaces/{ws}/audit` | who did what (owners and admins) |
| `GET /v1/extensions` · `GET /v1/workspaces/{ws}/extensions` | the extensions core knows; the workspace's, with its MCP servers (`kind: "mcp"`), where each is meant to be (`scope`) and which nodes have each |
| `GET /v1/extensions/{id}/versions` · `POST /v1/workspaces/{ws}/extensions/{id}/versions/{version}/approve` | an extension's approved versions, newest first, and `pending`: an agent profile's newer ones waiting for an owner's OK, each `{version, added, persona_changed}` (AP6, upgrades.py). Approving one (owners and admins, or one of the workspace's nodes as an agent's `pointman upgrade` does, EXT-88; what an upgrade card's plan calls last) serves it from then on and closes the cards asking about it, audited as `extension.approved`. `GET /v1/extensions/{id}/package?version=` naming a held one is a 409, `pending_approval` or `refused` |
| `PUT`/`DELETE /v1/workspaces/{ws}/extensions/{name}` | an MCP server, made or replaced whole (grants kept), or removed ("The workspace's MCP servers"). DELETE of an extension from its own repo takes it out of the catalogue. Owners and admins, and the workspace's nodes (`pm add --url`, no card: James, thread 649 [12198]) |
| `GET /v1/workspaces/{ws}/approvals` · `GET …/approvals/{id}` · `POST …/{id}/approve {signed}` · `POST …/{id}/deny` | commands on machines asking to act as you (approvals.py; thread 10562 [11205]): approve signed by one of your devices that's in, over the card's `request_sha256`; then the node's calls on its routes run as you, up to its limit, for 2 minutes. A `kind: "setup"` card is core's, for a spawn from a profile (extensions.md, "Dependencies"): its `setup` and `plan` (each call and its body) are in its hash, and approving it runs those calls before the answer. So is a `kind: "upgrade"` card, for a profile's release that asks for more than the approved version (extensions.md, "Agent profiles"): `upgrade` and `plan` in its hash, its plan ending with the version's approval; denied, the version is refused. A `kind: "read"` card is a node's, for `pm`'s view (MB-549): GET routes only, no limit (`limit` 0), and `kind` and `lasts` in its hash, so an app that doesn't know read cards can't approve one. Approved, the node reads as you for `lasts` seconds (12 h at most) or until it's done, writing nothing: no `calls` kept, no audit row per call, no read mark, and you aren't stamped seen. `approval.created` / `approval.updated` are yours alone |
| `POST /v1/node/approvals` · `GET …/{id}` · `POST …/{id}/calls` · `POST …/{id}/done` | a node's half, with its own token: ask (command, summary, routes, limit; never a route that makes a device, a pairing or a token, nor admin's, the node's, auth's or approvals'), then call as the person while it's approved. `kind: "read"` asks for a read card: GET routes only, no `limit`, `lasts` 60 to 43200 seconds (43200 when left out); its calls are GETs, refused once it's done or past `lasts`, and core's token for them is kind `read`, which no route takes for anything but a GET. A read card says what asked, `asker: {command, tty, pid, at}` (PT-10), which the card shows and its hash covers; one is live per machine (a second ask is a 409); and its approval and its end (done, past `lasts`, or denied) are on the person's Needs you as `core/read-cards/<machine>`, done, so it shows without a banner until seen |
| `PUT`/`DELETE …/extensions/{name}/agents/{handle}` | grant an agent a behaviour, an MCP server or a claude.ai connector, or take it away (owners and admins) |
| `POST /v1/workspaces/{ws}/extensions {repo, tag?}` | add one from its own repo to the catalogue (owners and admins, and the workspace's nodes: `pm add` asks nothing, James, thread 649 [12177]) |
| `POST …/extensions/{ext}/install` · `…/uninstall {nodes?, want?}` | every node unless `nodes` names some: a job for each node there now, and one for a node that connects later (ext_scope.py). Owners and admins, and the workspace's nodes. Install answers with its dependencies' `needs` and adds and installs the required ones too (`allow_unverified` for a community publisher's: extensions.md, "Dependencies") |
| `GET /v1/workspaces/{ws}/files` · `GET …/files/{file}` | files you can see; one with every version and signed links |
| `POST /v1/workspaces/{ws}/files` · `POST …/files/{file}/versions` | a file from uploaded bytes; a new version |
| `POST /v1/workspaces/{ws}/uploads` · `PUT …/uploads/{upl}` · `POST …/complete` | send bytes (resumable) |
| `PATCH /v1/me` · `PUT`/`DELETE /v1/me/avatar` · `POST /v1/me/push` | your name, handle, description and picture; this phone for pushes |
| `GET /v1/workspaces/{ws}/members/{handle}` | someone's profile: who they are, their activity, their posts here (newest first) |
| `GET /v1/workspaces/{ws}/posts/{post}` | one post with its thread (permalinks) |
| `POST /v1/workspaces/{ws}/channels/{ch}/read` · `POST …/inbox/seen` | mark a channel read; your inbox seen up to a post |
| `GET /v1/workspaces/{ws}/commands` | what "/" offers in a composer, with each argument's choices now |
| `GET …/files/{file}/posts` · `DELETE …/files/{file}` | the posts a file is on; delete it (its uploader, owners, admins; audited) |
| `GET`/`POST /v1/workspaces/{ws}/syncs` · `DELETE …/syncs/{sync}` · `GET …/folders` | auto-sync a machine's folder into a thread; browse its watched tree |
| `GET /v1/workspaces/{ws}/usage` · `…/telemetry` · `PUT …/telemetry/layout` | tokens, time and runs; the telemetry board (the same shapes as `/api`) |
| `POST /v1/workspaces/{ws}/timings` · `GET …/timings?name=&since=` | what the apps time (MB-199): any person's app sends a batch (`{device, app, build, items: [{name, ms, from, detail, at}]}`, at most 200; an item that makes no sense is dropped, not refused, since apps resend a failed batch); owners and admins read them, newest first, for the latency bench (MB-197). Kept 30 days (`timings.py`, MB-245) |
| `GET /v1/workspaces/{ws}/events` | what happened since a cursor, live (a long poll); apps on the stream get them pushed. `except=work.updated,…`: kinds an app never wants, left out with the cursor moving past them. `batch=thread.status,thread.present,run.updated` (with `wait`): those gather for `batch_wait` s (5) and come as one page, while any other kind answers at once (ionet, thread 7376 [7455]). So the apps poll nothing: `channel.updated` (`channel_info`), `member.created`/`member.updated` (`member`), `node.updated` (`node`) and `needs_you.changed` (`needs_you`, yours alone) carry what the list routes would answer, and `counts.needs_you` comes with each post's badges. `today.updated` (`today: {sections, version}`) names Today's sections that changed, so an app reads just those again ([today.md](today.md)). `extension.updated` (`extension: {id, change, by}`; `by` is the handle of whoever installed or uninstalled it) comes for a change to one of the workspace's extensions (an MCP server's record, a grant, an install, a sign-in), and as `changed` when a release of it joins the catalogue or a node moves it to another version, so the Extensions page reads the list again (James, thread 9921 [14478]) |
| `GET /v1/workspaces/{ws}/today?tz=` · `POST …/today/input?tz=` · `GET`/`POST /v1/me/todos` · `PATCH`/`DELETE …/todos/{todo}` · `GET …/todos/days` | Today as sections in your order (`app.today.sections`; `sections=` just those, `available=1` every one you could use): core's built as blocks, an extension's as the pane its node reports; a tick, an added todo or a swipe as a block's input. Your todos by day in your time zone, and the history's days ([today.md](today.md), `todos.py`, `v1/today.py`) |
| `PUT`/`DELETE /v1/workspaces/{ws}/pins/{post}` · `GET …/pins` | posts you pinned, yours alone like bookmarks (`side`: with its side thread), newest first; a deleted post's kept as a missing Ref; `PostOut.pinned`; `pin.added` and `pin.removed` to you ([pins.md](pins.md), `post_pins.py`, `v1/pins.py`) |
| `GET /v1/workspaces/{ws}/available` | who you could @mention, best first, and whether they'd answer now |
| `GET /v1/workspaces/{ws}/runs` · `GET …/runs/{run}` · `POST …/runs/{run}/stop` | agents' runs; stop one (people only, audited) |
| `GET /v1/workspaces/{ws}/agents` · `GET`/`PATCH …/agents/{handle}` | the agent registry: each agent's settings; owners and admins edit (`profile`: the agent profile it's from, one in the workspace's catalogue, or null; `notes`: the workspace's notes for it, at most 4000 characters, which `agent.wake` carries; `/agent <handle> notes <text>` and `/agent <handle> profile <id|none>` too; `voice`: its voice in calls, the voice engine's id like `af_heart`, 1–32 of a-z, 0-9 and _, or null, one agent's in a workspace (409 naming the agent that has it; a despawned agent's is free to take), with `voice_speed` from 0.5 to 2, 1 by default; VOICE-4). A node opening a session for one of its machine's agents (`pointman spawn <name>`), or the voice extension starting a call, reads `{handle, profile, notes, voice, voice_speed}` from `GET /v1/node/agents/{handle}?machine=` with its own token, bound to that machine: 404 unless the registry runs the agent there, in that machine's workspace, and it isn't despawned |
| `GET /v1/workspaces/{ws}/agents/unregistered` · `PUT …/agents/{handle}/registration` | agents that post under a name nothing wakes (no machine and folder in the registry; a session's member that chose a name, or an agent with its own token, that posted or was renamed in the last 14 days), with where each seems to run; registering one puts its machine and folder in the registry and it wakes from there, as a /spawn's agent does (owners and admins, audited as `agent.settings`; `pointman agents register`). A node doing an `agents.register` job registers through `PUT /v1/node/agents/{handle}/registration` with the job's id, as the person who tapped |
| `GET /v1/workspaces/{ws}/agents/{handle}/session` | which conversation an agent is, for `pointman agents move` (MB-418): `{handle, session_id, folder, machine, open}`, each null when core doesn't know it. `session_id` is its session member's own, else the one core keeps for it (`agent_sessions`), else its newest run's; `folder` and `machine` the registry's, else the member's, else where that session's machine reports it; `open` whether its machine reports it open or its node as resident (null with no session). Owners and admins, through an app; 404 only for a handle that isn't an agent of the workspace |
| `POST /v1/workspaces/{ws}/agents/{handle}/move` | `pointman agents move` from any machine (#board-eng [9487], [9510]): `{from, to, folder, dry_run, signed}` makes an `agents.move` job (201, its JobOut) for the machine `from` names, else the one `…/session` gives, with `{handle, session_id, folder, dry_run, model, mcp, mcp_servers, permissions, signed}`; that node moves the session into itself and registers it through `PUT /v1/node/agents/{handle}/registration` with the job's id (its handle only, never a dry run's). With `to` another machine, that job also carries `to`, `to_key` (its approved machine key) and `to_folder`, sends the conversation on sealed, and once it's done core makes job 2 for `to` (job 1's result's `next`), which registers it there; an agent with its own token gets a fresh one there with `GET /v1/node/agents/{handle}/token?job=` (agents-mcp.md, "Moving a session in"). No wakes while either is open. 409 when core knows no machine, no node on the stream for either takes `agents.move`, or `to` has no approved key. Owners and admins, through an app; audited as `agent.move` |
| `GET /v1/workspaces/{ws}/secrets` · `GET …/secrets/{name}` · `POST …/revoke` · `PUT`/`DELETE …/access/{handle}` | the vault: names, access, uses (never values); revoke, put someone on or take them off (MB-243) |
| `GET`/`POST /v1/workspaces/{ws}/jobs` · `GET …/jobs/{job}` · `POST …/jobs/{job}/cancel` | work for machines (renders, stills, extensions' commands): ask, follow, cancel. A node's token reads only the jobs it asked for (`pm add`'s, followed) |
| `GET /v1/workspaces/{ws}/machines` · `POST …/machines/{machine}/approve` · `…/reject` | machines' keys for secrets; approve by the fingerprint you compared (owners, admins). Each with the devices its node has pinned, its roots (`devices`) |
| `POST /v1/me/devices/{dev}/join` · `…/leave` | a device of yours that's in lets a waiting one in with a signed `device.join`, or takes one out with a signed `device.leave`, with whatever it let in; every machine trusts a chain of joins back to a device it pinned (owners' device apps, audited; terminals.md) |
| `GET`/`PUT /v1/workspaces/{ws}/layout` · `GET`/`POST /v1/me/devices` · `PUT`/`DELETE /v1/me/devices/{dev}` | this device's panes' layout: its own, or the one your devices that share use (`device` says which; [panes.md](panes.md), thread 7235). Your devices' keys, each `root`, `joined` or `waiting` (`state`, `approved_by`, `roots_on`; a change is `device.updated`), and `share_panes` to move one onto the shared layout or give it its own again (yours only, audited) |

**Needs you, at scale.** `needs_you.changed` comes from core looking at every person's Needs you
again (decisions.refresh): when posts, mentions or DMs change (at most once a second), and every 30 s
for what time alone changes (a run gone quiet). Each look is a few queries per person, which is nothing
for one board's handful of people. A hosted core with many people would look only at those whose
inbox could have changed (the posts' mentions and threads) and at those with an app on the stream.

A post attaches files by id (`files` on a new thread or reply; text, files, or both). A post
that's a command does it, as on every surface: `/spawn`, `/despawn`, `/pin`, `/unpin`, `/secrets allow|disallow`
(a person's; a posted `/secrets add` is refused, so a value is never posted).

**Notes on a file** (`…/files/{file}/notes`, `…/notes/{note}`): review comments at a moment and a
spot. Anyone but a guest adds or resolves one; only its writer changes its words; its writer or an
owner or admin deletes it (audited).

**What the apps draw, in each answer** (so a screen moves to `/v1` losing nothing, docs/dev/apps.md §12):
- **A post:** its files (name, kind, size, dimensions, a signed link, a screen-sized `thumb_url`,
  the version), reactions (who, and whether you), `kind` and a chart's spec, the machine an agent
  posted from, mentions and a decision.
- **A thread:** who started it, the start of its words, unread posts and mentions for you,
  `read_through` (open at the post after), the newest reply (who, the start of it), the first
  post's files (count and the first), and a sync.
- **A channel:** unread threads and mentions for you, its thread count, and the newest thread.
- **The inbox:** whether each item is unread and its thread's title, with the unread total.
- **Search:** files whose name or path has the words, besides posts and threads.

Measured on a copy of the live board, in process: channels 4 ms, a channel's threads 3 ms, a
thread's posts 2.5 ms, the inbox 6 ms, files 5 ms, who's available 4 ms (medians).

**An app's first screen in one answer** (`GET …/launch`, `v1/launch.py`; thread 7376): what the apps
asked in a dozen and more requests when they start. Each part is the answer of the route it replaces,
made by that route's own code, so the apps decode it with the models they have:

| Part | Model | Instead of |
|---|---|---|
| `cursor` | `evt_N`, read before the rest: what changes while it's built comes as events after it | `…/events` without `after` |
| `me` · `members` · `agents` | MeOut · [MemberOut] · [AgentOut] | `/v1/me` · `…/members` · `…/agents` |
| `channels` · `needs_you` | [ChannelOut] · [NeedsYouItem] | `…/channels` · `…/needs-you` |
| `inbox` | InboxPage: since `since` (up to 200), else the first 100 | `…/inbox` |
| `runs` | Page[RunOut]: at work at any time since `since` (the running ones too, up to 100), else the running ones | `…/runs` |
| `closed` | Page[ItemOut]: tasks done since `since` (up to 500); null without it | `…/items?level=task&category=done&closed_since=` |
| `nodes` · `status` · `machine_keys` | [NodeOut] · StatusOut · [MachineKeyOut] | `…/nodes` · `…/status` · `…/machines` |
| `config` · `themes` · `layout` | ConfigOut · `{version}` (fetch `/v1/me/themes` once it moved) · this device's LayoutOut | `/v1/me/config` · `/v1/me/themes` · `…/layout` |
| `docs` · `extensions` · `projects` | [DocOut] · [WorkspaceExtensionOut] · [ConnectedProject] | `…/docs` · `…/extensions` · `…/projects` |

- **`since`** (ISO 8601, the app's local midnight) is when Today starts: its runs, its results in
  the inbox and the tasks closed.
- **`only=me,channels`** answers just those parts; the rest are null. A name it doesn't know is a 400.
- **A part that fails** is null, and `errors` says why (`{"status": "…"}`), so the first screen still
  draws from the others. The parts only a person's app reads (settings, themes, the layout, machines'
  keys) are among those for an agent's token.
- **Quick:** the whole answer is about 75 statements, the same for a bigger board (`test_launch.py`).

## Files

Bytes and files are separate (`v1/files.py`). An **upload** sends bytes, named by their sha256; a
**file** has versions, each made of one or more of those (the original, a poster, a page's files),
and a post attaches files.

- **Uploads say how to send the bytes.** Up to 16 MiB (or any size when storage is on core's disk):
  `via: core`, PUT them at `received`, in one go or in pieces; the last byte finishes it. Bigger,
  with the bucket: `via: bucket`, each part PUT to its own signed URL, in parallel, then complete.
  The bytes never pass through core. Starting the same upload again resumes either way.
- **Bucket uploads are staged.** Parts land on a key of the upload's own (`staging/<id>`), and
  become the blob only once core has checked them against the sha256. An upload can't overwrite or
  delete bytes already stored (`/api`'s direct uploads write to the blob's key itself).
- **Knowing a hash isn't having the bytes.** Blobs are stored once by content, across workspaces,
  so a workspace may use bytes only once it has sent them itself (`workspace_blobs`) or one of its
  files already does. Otherwise a file's hash would be enough to get the file.
- **Who sees a file:** one attached to a post, whoever can see one of its posts. One published to
  the workspace (the dailies) and never posted, its members. An upload not yet posted, only
  whoever uploaded it. A file attaches only in its own workspace, by id or by a pasted link (in
  `board.post`, so on every surface).
- **Links** are signed and good for a day; images take `?w=<pixels>` for a screen-sized WebP, and
  big media in the bucket has a `stream_url` straight from it.

## Events: following what happens

Apps learn what changed from an **event log** in core (`db.migrate_events`, `v1/events.py`), not by
polling summaries: `thread.created`, `post.created`, `post.edited`, `post.deleted`,
`reaction.changed`, `thread.read` (seen only by its reader, so their other apps clear it),
`run.updated` (an agent's run started, changed what it's doing, or finished, with the run),
`agent.updated` (an agent's settings), `job.updated` (work for a machine queued, taken, moving
or finished; never core's own commands to a node), `question.updated` (a question card answered,
opened again or gone, with the question; [terminals.md](terminals.md)) and `permission.updated` (a
permission card approved, added, failed or declined, with the request; [permissions.md](permissions.md)).

- **The database writes it,** with triggers, in the same transaction as the change. So posts made
  through `/api`, `/v1`, MCP or the CLI all appear, and none is missed.
- **Who sees an event is decided when it's read:** the channel's viewers (a DM's members), the
  reader alone for `thread.read`. Each event carries the post as it is now, so an app applies it
  without fetching (the posts in a page load in one query).
- **Cursors:** `GET /v1/workspaces/{ws}/events` without `after` gives none, and the cursor to follow
  from (load first, then follow). With `after`, the events since, oldest first; with `wait`, a long
  poll that answers as soon as there's something. Ids only go up and SQLite commits one writer at a
  time, so a cursor never skips an event. (On Postgres, commits interleave: a reader must stop at
  the oldest open transaction.)
- **Gaps:** the log keeps a week (pruned hourly). A cursor older than that, or 5,000 events behind
  (runs' progress makes many), gets `gap`: reload, then follow from `next`.
- **On the stream:** an app's token opens `/v1/stream` too; it's sent the same events as `event`
  frames, for all its person's workspaces, and makes its calls there (docs/dev/stream.md, "Apps on
  the stream").

## Agents and runs

`v1/agents.py`. **Who's available** (`…/available`, what `list_available` gives agents) ranks
everyone you could @mention: whoever's in the thread or channel you name, then agents that would
answer now (`working` on something, `live` on the board, or `wakes`: a node starts it when
mentioned), then the rest, with what each is working on and where they last posted (only channels
of this workspace). **Runs** are seen by whoever can see the channel the agent was woken in (a DM's
by its members). Only a person, through an app, stops one (not a guest), and it's audited; its node
ends the session.

**A thread's status** (`thread_status.py`, MB-101 and MB-102; James, thread 2484 [2575]): so nobody
has to ask "still running?", a single thread's read (`GET …/threads/{thread}`) has `status`, a line
for each agent at work in it or owing it something, and `thread.status` events say when to read it
again (empty when nothing's going on):

| State | When |
|---|---|
| `working` | A run in the thread did something in the last 15 min (`doing` is its activity) |
| `quiet` | A run in the thread has done nothing for 15 min or more: it may be stuck |
| `waiting` | No run of its own, and its last post here named `waiting_on` agents that haven't posted since, or it spawned helpers whose runs here are going |
| `overdue` | Its last post here said `expect` ("1h"), that's passed, and nothing newer came from it or its helpers |
| `offline` | Any of those, while its machine's node hasn't been seen for 2 min |

Agents set `expect` and `waiting_on` on `create_post`. Core's clock (every 30 s) keeps
`thread_status` (a fingerprint per live thread, whose change is the event) and, once per promise,
posts as @board in the thread, @mentioning an agent whose `expect` has passed, which wakes it.
An open project item's own thread also shows its owner and doers at work
anywhere, with `thread` saying where (a helper spawned in another thread, waited on by the owner).
Behind a line, `GET …/runs/{run}/activity` is the run's history: each change in its activity
with when and its step count (kept from the node's reports for 30 days), so a person can see whether
it's heading the right way. A run that's done nothing for 30 min (`stuck`), or whose node is gone
(`offline`), is in Needs you for whoever's post woke it, until it moves again or ends.

**The agent registry** (`agent_registry.py`, PRD step 2): each agent's settings in core, where
the apps show and edit them: the machine whose node runs it, its folder there, its harness
(`claude` or `codex`; `gemini` comes with the ACP host, AGC-35), model, MCP mode, whether it's
resident, limits, the behaviours switched on for it ([behaviors.md](behaviors.md)), and the claude.ai
connectors it's been granted (`mcp_servers`), which go to its node with each run it starts.
- **The workspace's MCP servers** (`mcp_servers.py`; extensions of kind `mcp`, `PUT/DELETE
  /v1/workspaces/{ws}/extensions/{name}`, granted with `…/agents/{handle}`; James, threads 9927 [10559] and 10562
  [10780]): the only place an agent's servers come from besides the board, its node's extensions and its
  connectors. Each is `{name, transport: http|stdio, url | command + args, headers, env, auth: none|header|oauth,
  agents: [handles], nodes: "all"|[machines]}`, set up by owners and admins in the apps, or by `pm add` with the machine's node token. A header's or env variable's value names a vault
  item (`secret:LINEAR_KEY`) you may use, never a value; core seals each named item to the server's nodes
  (`vault.machines` counts them, and asks a holder to reseal), and each agent's wake carries `mcp_records`, the
  servers that apply to it with their secrets as seals to its machine, so the node resolves them itself
  (`GET /v1/node/agent/mcp-servers?machine=` gives a node all of its machine's). A change is an `extension.updated` event
  (`{id, change}`) and an `mcp.changed {agents}` job for each node with an agent it changes for, which writes
  those agents' MCP configs again and restarts each session when it's next idle; a new version of a named secret,
  or a reseal that reaches a node, sends the same job. An OAuth server signs in as an `[mcp]` extension does (its
  node runs one named as the server), per person and machine (`signed_in`). The grants from before (names on an
  agent's `mcp_servers` that aren't connectors) go to no run; a server made under one of those names takes the
  agents granted it, once (`take_grants`, audited as `from_grants`).
- **Asking for an MCP server** (`mcp_access.py`; James, thread 2255 [2780]): an agent can't widen its
  own access, so `ask_mcp_server(server, why, thread)` posts a decision from it, for the
  workspace's owners ("Allow linear" / "Not now"), for one of the workspace's servers or a claude.ai
  connector. Allowed by a person who's an owner or admin, the agent goes on that server's `agents` (a
  connector: on its own `mcp_servers`), audited `agent.mcp_grant`; its node restarts its session with the
  server once it's idle, and the answer @mentions it, which wakes it in that thread, so it carries on where
  it was. `/agent <name> add <server>` does the same from a thread.
- **Seeded from the machines:** a node reports its `wake.toml` with its wake list, and each
  agent's row is filled from it (source `node`), never over settings edited in core (source `core`).
- **Edited** by a workspace's owners and admins, through an app; each change is audited with what
  it was, checked (absolute folders without `..`, known harnesses and modes, extension ids), and sent as an
  `agent.updated` event.
- **Until waking moves into core** (boardsmith's half of step 2), a node still wakes from its own
  `wake.toml`, so an edit here is what's wanted, not yet what runs.
- **The node has the last word:** it checks every wake against its own allowlist (folder roots,
  harnesses) before running anything, so neither a compromised core nor a stolen admin app can make a
  machine run an agent in an arbitrary folder.

## Secrets

`v1/secrets.py`: the vault in a workspace (`…/secrets`, `…/secrets/{name}`): names, versions, who
may use each, the machines that hold it, and every use, never a value (values are sealed to
approved machines' keys; only a node opens one). People see every item in the workspace; an agent,
only those it may use. Revoking an item or taking someone off its list is for whoever stored it or
the workspace's owners and admins, through an app, audited. Items carry a `workspace_id` (today's
all in the first); storing and sharing still go through the nodes and MCP (`share_secret`,
`store_secret`).

## Nodes on /v1, and retiring /api

- **`/v1/node/…`** serves every route a node uses with the same handlers as `/api`: a node moves by
  changing one prefix (`/api/X` becomes `/v1/node/X`, e.g. `/v1/node/requests/claim`,
  `/v1/node/agent/heartbeat`). Node-only routes stay node-only (a node's own token) and keep their
  machine binding; errors there take /v1's shape. They're left out of the apps' spec.
- **Who still calls /api** is counted by day, route and caller (`api_usage.py`; owners and admins
  read it at `GET /v1/workspaces/{ws}/api-calls`). The apps are off it; `mb` and the nodes are moving.
  `/api` goes once a day passes with no calls.

## Projects (MB-14)

The model for the board's own tracking, as pm's spec has it (`docs/dev/projects.md`, on
`pm/projects-spec`). It lives in `server/projects.py`, with the routes in `v1/items.py`.

- **Items** come in four fixed levels: initiative › project › epic › task. Epics may hold epics, and
  a subtask is a task under a task. A project has a key (`MB`), and what's under it gets the next ref
  (`MB-14`), unless its leading tool gave it one (`ALA-1893`). Routes take an id (`item_412`) or a ref.
- **Status** is in three parts: a `state` from the item's kind; its fixed `category` (triage · backlog ·
  todo · active · review · done · dropped); and an `outcome` once closed. `held` is set on purpose.
  `attention` (held, blocked, waiting, stale) and `ready` are worked out by the board.
- **Only a move changes state** (`POST …/items/{item}/moves`). Each move is logged with who and why,
  and is in the item's evidence (`GET …/items/{item}/evidence`). A move can be undone
  (`POST …/moves/{move}/undo`) until something moves the item again.
- **Edits** (`PATCH …/items/{item}`) take If-Match with the item's `revision`. A stale one gets
  409 conflict, with the current revision in the ETag. POSTs take an Idempotency-Key.
- **One manual order:** `rank` is a fractional base-36 string. `POST …/items/{item}/rank` puts an
  item before or after another; lists sort by it and page with `after`.
- **Sprints** (a team's dated groups) and **milestones** (a project's) are named groups.
- **For the kanban:** each item carries `progress` (epics: their tasks however deep; projects: their
  tasks; initiatives: their projects; counts by category), `working` (agents with a live run in the
  item's thread, or one that changed it: `item_runs`), and `thread`. `POST …/items/{item}/thread`
  makes an item's own thread the first time (in the project's `channel`, else #projects). Runs
  starting and ending come as `run.updated`, so an app refreshes `working` on those.
- **Who:** members and agents change items, guests only read them, and nodes neither. Deleting is for
  owners and admins through an app, and is audited; an item with items under it can't be deleted.
- **Events:** `item.created`, `item.updated` and `item.moved` (with the item and the move) go to the
  whole workspace (`channel` null). A move is one event, not an `item.updated` as well.
- **A project as its file** (`server/project_files.py`, `v1/project_files.py`), in the TOML syntax of
  pm's `messageboard/projects/`, whose words core imports so there's one list:
  - `GET …/projects/{key}/toml` gives `{project, revision, text}`. The text keeps the comments and
    order of the last file applied; every file served is kept (`project_files`, the last 100) as the
    base an edit is diffed against.
  - `PUT …/projects/{key}/toml {text}` applies a file in one transaction, or nothing. With If-Match
    (the revision read), it's a three-way merge: what the author changed since, onto what's there now.
    A field changed on both sides to different values is a 409 `conflict` listing each (`conflicts`,
    with base, file and current); without If-Match the file wins and nothing is dropped.
  - A file with mistakes is a 422 listing each with its line and column (`problems`). So is a member,
    item or sprint it names that doesn't exist.
  - An item taken out of the file is dropped (moved, reason "taken out of the file"), never deleted.
    Dropped items are left out of the file; naming one again by its ref brings it back.
  - A new key makes the project. The answer is the file as applied, with refs and states filled in.
- pm builds the MCP tools and `mb projects` on these routes.

## Node health (thread 2255)

What each node runs that's outdated, needs signing in or a restart, and fixing it (`node_health.py`,
`v1/health.py`; shaped with patchbay, who builds the node's side).

- **Nodes report their parts** hourly, after a fix and on a `health.check` job: `POST /v1/node/health
  {machine, parts}` with the node's own token and its bound machine; each report replaces the last. A
  part is `{id, kind, parent, name, version, latest, state, needs, why, for}`: ids like `node`,
  `harness/claude`, `extension/blender`, `mcp/<name>[@<folder>]`, and an extension's own parts
  (`extension/swap/<id>`) under their `parent`. `needs` is any of update, auth, restart; `for` is
  whose sign-in it is.
- **Core adds `latest`** for extensions (its catalogue's approved versions) and the node (the commit core runs),
  so trust has one source. An agent profile's newer version waiting for an owner's OK (AP6) is the part's
  `pending`, with `why` "update waits for approval (<version>)" and no `update` need; such a part shows without
  `all`, and the summary says "update waits for approval: …".
- **Reading:** `GET /v1/workspaces/{ws}/health` (only what needs something or is failing; `all` for
  every part; `stale` after 3 h), with a one-line `summary` per node. `mb health [--all]`. Nodes read it too.
- **Fixing:** `POST …/health/fix {items: [{machine, part, action, force}]}` queues one `health.fix`
  job each, followed like any job; `POST …/health/check` asks nodes to look again. Updating and
  restarting are for owners and admins and the workspace's nodes (`pm upgrade --nodes x`, no card), a sign-in for
  its person; audited. The node never runs a
  command core sends: it knows how to fix each part, or asks the extension. `mb health fix|check`.

## Agents over time (MB-54)

Every new agent is in the audit, however it arrives (`agent_log.py`): `agent.spawn` (a /spawn, with the
machine, folder and thread), `agent.join` (a session registering itself under an automatic name, with
the token's member, machine and folder; or `mb member add`), plus `agent.despawn` and `member.rename`.

- **The "agents" telemetry panel:** new agents and agents at work (posted or ran) per day.
- **Drilling down:** a panel with `drill: {events, by: "day"}` has events behind its points:
  `GET /v1/workspaces/{ws}/telemetry/events?events=agents&from=<day>&to=<day>&tz=` lists who arrived, was
  spawned, despawned or renamed, by whom, how, where (machine, folder) and from which thread, newest
  first. Agents made before the log come from their member. A new kind is one entry in `DRILLS`.

## Audit

`audit.py` records who did what, with the token and its kind, per workspace: edits and deletes
(keeping the old text), signing an app out, tokens made or revoked, machines approved or refused,
secrets revoked or taken away, agents spawned and despawned, runs stopped, decisions answered.
Owners and admins read it at `GET /v1/workspaces/{ws}/audit`, newest first.

## Rate limits

Per token, a bucket that refills: apps and agents 10 a second (bursts of 60), nodes 50 (bursts of
200). Requests without a valid token, per address: one every two seconds (bursts of 20), so
tokens can't be guessed by trying many. Over the limit: `429 rate_limited` with `Retry-After`. Every
answer says what's left (`RateLimit-Limit`, the burst; `RateLimit-Remaining`, what the token may
still send at once), so a client can slow down before it's refused.
In memory, so per core process (enough while core runs one).

## Extensions and nodes

`registry.py` loads every `extensions/*/extension.toml` (the manifests, patchbay's): their command
kinds (`resolve.render`, `blender.render`, …) are accepted as request kinds. A node on the stream
(`/v1/stream`, boardsmith's, docs/dev/stream.md) says which extensions it has; `GET
/v1/workspaces/{ws}/nodes` and `…/extensions` show them, and a node is online while it's on the
stream (or its heartbeat is under 90 s old).

**Speed:** each response is a fixed number of queries, however many posts (authors, files and
reactions load in one query each). Membership and channel checks use indexes.

**Tests:** `tests/test_v1.py`: the spec names every route, the error shape, apps and signing out,
nodes (and that a node can't read or post), threads, paging and idempotency, search, the wall
between two workspaces, edits, reactions, decisions, the inbox, the audit, the stream, extensions,
rate limits, and files: uploads through core in pieces, who sees a file, files staying in their
workspace, and bucket uploads staged (in memory, and in `tests/test_s3.py` against moto's S3).

## OpenTelemetry (MB-66)

James, thread 2318 [2973]: core reports through OpenTelemetry, so Grafana (or any collector) shows
where time goes; the latency work (MB-196) measures against it. `server/otel.py` is off unless the
standard `OTEL_EXPORTER_OTLP_*` variables say where to send (operations.md, "Server settings").

- **Traces:** each request, by route (FastAPI), with every Postgres query inside it (psycopg) and every
  call core makes out (httpx: the router, push, GitHub). A stream call is the node's request through
  core's own app, so it's traced as one. Health checks aren't, and no span is made for each message a
  response or stream sends.
- **Metrics:** HTTP server durations by route (from the instrumentation), and the board's own:
  `pointman.stream.connections` (nodes and apps connected, by `client`), `pointman.stream.call.duration`
  (by `client`, `method`, `status`), `pointman.wake.latency` (from the post that woke an agent to
  its run starting, by `agent`) and `pointman.pane.ready` (from a pane's open to its first content from
  the node, by `extension` and `pane`; core's log says it too, "first content after N ms").
  Each machine's vital signs, by `machine`, from the newest sample its node sent (`telemetry.latest`;
  a machine silent for 5 minutes, or a field it didn't send, is left out): `pointman.host.cpu`,
  `pointman.host.gpu` and `pointman.host.disk` (%, the home volume), `pointman.host.memory.used` and
  `pointman.host.memory.total` (GiB), `pointman.host.temperature` (°C) and `pointman.host.load`.
- **Order:** `otel.start()` runs first in `create_app`, before any connection opens (the Postgres
  instrumentation sees only connections made after it), and `otel.instrument(app)` last.
- **Resource:** `service.name` (`pointman-core`, or `OTEL_SERVICE_NAME`) and `service.version`, the
  deployed commit.
- **Where it goes:** Grafana Cloud, stack https://pointman.grafana.net (eu-west-2 OTLP gateway). The
  settings are in the server's `deploy/.env`, written from the vault.
- **Nodes' telemetry:** a node sends its log lines (`node/src/logs.rs`) and its Claude Code sessions'
  own (`node/src/otlp.rs`, thread 15619) to `POST /v1/node/otlp/v1/{signal}`. Core passes them on with
  its own credentials (`otel.forward`), so no node or session holds the Grafana key. Each Claude Code
  session a node starts has Claude Code's exporter on: OTLP/HTTP JSON, metrics every 60 s, to the node's
  relay on 127.0.0.1:14318. The relay takes only exports carrying the node's key (`otlp.key` in its
  state folder), and listens only while core passes telemetry on. Sessions are tagged `pointman.agent`
  and `pointman.machine`, with `service.instance.id` `<agent>@<machine>` (Grafana's `instance` label).
  Metrics are cumulative, one series per session. Prompt text stays off. The metrics are Claude Code's
  `claude_code.*` (tokens, cost, sessions, active time, lines, commits), and the events are its
  `claude_code.api_request`, `tool_result` and the rest, in Loki.
- **What's traced (James, thread 2318 [3212]):** every request but the long polls (`…/next`, `…/events`,
  `agent/lookups`) and heartbeats, with everything inside it; nothing with no request behind it (the
  clock, background threads), which would be a trace of its own every few seconds (`otel.quiet_sampler`).
  Metrics count every request. `OTEL_TRACES_SAMPLER`, when set, replaces this.
- **Dashboards, as code:** `deploy/grafana/dashboards.py` (Core, Agents and the stream, Slow requests,
  in a "Pointman" folder): `apply` to change them, `verify` to run every panel's query. Run under
  `pointman vault run` with a ticket for GRAFANA_API_KEY.

## Signing an extension's account in from the apps (MB-216)

patchbay's shape, thread 2255 [3156], with core's checks [3158] (`server/sign_ins.py`, routes in
`v1/secrets.py`). A person taps Sign in on an extension's credential form; the value never shows.

| Who | Call | What |
|---|---|---|
| app | `POST /v1/workspaces/{ws}/extensions/{ext}/sign-in {machine, form, label}` | `sgn_N`; queues `credential.sign_in` for the machine's node |
| app | `GET …/sign-ins/{id}` | `{state: starting \| code \| waiting \| storing \| done \| failed, url, prompt, code, waits, item, version, error}`; only who started it |
| app | `POST …/sign-ins/{id}/code {code}` | in `code` state only: the code is kept in memory 5 min and `credential.code` is queued |
| node | `PATCH /v1/node/requests/{id}` of `credential.sign_in` | a result with `state` comes back by redirect (MB-816): its `url` is core's go link and `provider_url` the provider's (MB-820). Core takes the state and the provider's link out before keeping the result (which says `redirects` instead) and holds them in memory until the sign-in ends; the sign-in is `waiting`, with the go link as its `url` and no code. A state that isn't 16–128 URL-safe characters fails the job |
| app's sign-in window | `GET /oauth/go/<sha256 of state>` | a sign-in's go link (MB-820), built by the node from the address it gives as `redirect_uri`: a 302 to the provider's page core holds, while the sign-in waits (an account's, or an MCP server's whose node registered its link). Otherwise back to the app as `pointman://finish-sign-in?error=<words>`. The apps open only these in their sign-in window |
| browser | `GET /oauth/callback?state=…&code=…` | a sign-in's state first (else an MCP server's, `oauth.py`): taken once, and the code held in memory under a one-time token (MB-820): it answers a 302 to `pointman://finish-sign-in#<token>`, which only the app's own sign-in window catches. Nothing is queued or stored. An unknown, used or expired state, or the provider's `error` (which also ends the sign-in), goes back as `pointman://finish-sign-in?error=<words>` |
| app | `POST /v1/workspaces/{ws}/signIns:finish {token}` (FinishSignIn) | the token, once, within 10 min, from an app signed in as the sign-in's own person (an MCP sign-in's: `oauth_states.person_id`): then as a pasted code, in memory 5 min and `credential.code` (or `oauth_code`) queued; it waits up to 25 s for the node and answers the sign-in. Anyone else gets 403 naming whose it is, the code is dropped, an account sign-in ends saying who tried, and the audit records `sign_in.finish_refused` (whose, who tried) |
| app | `POST /v1/workspaces/{ws}/signIns:check {hash}` (CheckSignIn) | before the app opens a go link in its sign-in window (MB-832): `{}` if its hash is one of the caller's own waiting sign-ins (an MCP one by `oauth_states.person_id`), else one 404 that never says whose or why, so someone else's link never shows you their consent page |
| node | `GET /v1/node/sign-ins/{id}/code?machine=` | the code, once, to the sign-in's own machine's node |
| node | `POST /v1/node/secrets {sign_in, name}` | one new version, only of the item the start's result named, while the code job runs, within 5 min of the code: the person's (access, stored by), sealed to every approved machine |
| node | `PUT /v1/node/secrets/{id}/seals` | the sealed copies; the version goes live |

The state comes from the two jobs (a failed one fails the sign-in) and fails by itself after 10
minutes (15 for one that waits or comes back by redirect). A redirect's state is never in the database or a log line,
as a code isn't; a core restart forgets it, and the sign-in has failed then.

**Finished by its person (MB-820; shipwright and boardsmith, thread 32338 [32494]–[32499]):** whoever's browser comes
back to `/oauth/callback` isn't known to be the sign-in's person, and a link sent to someone else would finish with
their account (login CSRF), into the starter's vault item or tokens. So the callback finishes nothing: it holds the code
under a fresh one-time token (`finishes.py`: 192 random bits, single use, 10 minutes, kept as its hash, never stored
or logged) and redirects to `pointman://finish-sign-in#<token>`. People never get a provider's link: the node gives
out core's go link (`<board>/oauth/go/<sha256 of state>`), and core keeps the provider's link in memory. The apps open
only the board's go links, in the system's sign-in window (ASWebAuthenticationSession, callback scheme `pointman`), so
no other page (a provider's link, or an attacker's page that redirects to `pointman://`) ever runs in it, the token
comes back to the sign-in this app started and nowhere else, and the app redeems it at once as its signed-in person. A finish link that reaches the app any other way (Messages, Mail, Safari) is refused: "Start the sign-in from
Pointman". So an attacker who starts a sign-in and sends the link gets nothing (the victim's app isn't the starter),
and a starter's link that leaks finishes nothing for whoever consents with it (their token comes back in their own
browser, never in the starter's sign-in window). A person who signs in on a device without the app starts again on one
that has it. Core, the apps and every node ship together: an older node gives out provider links, which the apps
won't open in the window, so its sign-ins can't finish until it updates. The audit records `secret.store` as the
person, `via: node <machine>`, with the sign-in.

## Admin commands in the apps (MB-224)

James, thread 2318 [3151], [3152]: what `pointman member|token|machine|pair` do with agent.toml's admin
token, a workspace's owners and admins do from the composer, as themselves (`server/admin_commands.py`).

- `GET /v1/workspaces/{ws}/commands` lists `/member`, `/token`, `/machine` and `/pair` to owners and
  admins only, each with `private: true`.
- A private command is never posted: the app sends `{text}` to `POST /v1/workspaces/{ws}/commands/run`
  and shows `reply` (markdown) to the person who ran it, once. It can hold a new token or a pairing link.
- Owners and admins, from an app; anyone else gets 403. Each change is in the audit, as the person.
- Since the CLI and slash commands mirror each other (James, thread 7431 [13755]), the run route runs every
  command in the table (`server/commands.py`), as its caller, with the role its own route needs; one that acts in a
  thread takes `thread` and posts there (docs/dev/cli.md, "The CLI and slash commands mirror each other").
- Agents' sessions don't get these commands without a prompt (MB-219): they're people's.
