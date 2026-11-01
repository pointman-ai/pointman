# Node-local: work on one machine doesn't go through core (MB-730, step 2 design)

**Status:** item 1 (listener, attach, `node.state`) live since 58bd842c; item 2 (the vault cache) built, below. **Rule:** core keeps the
record (posts, threads, tasks, permissions, the audit log); the node does the work it can do alone and tells core
afterwards. Numbers are from step 1 (post 27606): a core call is ~205 ms on the wire, the listener 0.4 ms.

## 0. Two pieces every kind uses

**The local API.** The node's listener on `127.0.0.1:7744` runs whenever the node does (today only while a terminal,
video or call pane is open). A new path `/local`, a WebSocket carrying typed frames (a `node_local.proto` beside
`stream.proto`, protobuf JSON, unknown fields skipped), one request id per call. Terminals keep their own paths.
- **Attach (no clock, no core):** the node says `hello` with a 16-byte challenge and its machine; the app answers
  `{"t": "local_attach", "device", "challenge", "signature"}`: its device key's usual signature (`pointman-sig-v1\n` +
  payload, ECDSA P-256, raw r‖s, which DeviceKey already makes) over a payload that is never JSON, so no signed request
  made for anything else can attach: `pointman-local-attach-v1\n{machine}\n{workspace}\n{node challenge}\n{app
  challenge}` (both challenges as the base64 they were sent in). The node's challenge is fresh on each connection, so an
  attach recorded earlier is useless. The connection is then the session: no signature per call, so no extra Secure
  Enclave or Keychain use (MB-720). A session ends at 8 h, on close, after 15 s of silence (the app pings every 5 s), when
  the device stops being trusted here (checked every 15 s), or when the node's own identity changes (its machine key
  file, so a re-approved key); the node says `local_closed {why}` first.
- **Trust:** pinned devices (node-allow.toml) are always trusted, with no core. Joined devices: the chain core gave is
  already verified here against the pinned roots (joined.rs `check_chain`); it's now kept on disk
  (`<state>/trust/joined.json`) instead of 60 s in memory. Core pushes `devices.changed {fp}` on the stream and the node
  drops that device's connections at once. **Stream down:** a kept chain is trusted for 1 h (`local.trust_offline_minutes`
  in agent.toml, 0 to 1440), then refused (a leave can't reach us, so the grace is short). This is in joined.rs, so signed
  requests share it. On disk persistence of the chains is still to do.
- **Loopback in fact** (shipwright's condition 6): the listener is up from the node's start on `127.0.0.1` and `::1`
  only, and widens to every interface (as before) only while a terminal, video or call pane is open, going back to the
  loopback when none is. `/local` refuses any peer that isn't a loopback address, whatever the listener's sockets, and any
  request with a browser `Origin`. Nothing but a refusal is said before the attach. After 10 failed attaches within a
  minute a connection is closed unanswered. At most 8 sessions. A sealed session for other Macs on the network is its own
  later task.
- **Agents** reach the node over `mcp.sock` (0600, same user), which already has `ext.call`, `node.health` and
  `session.*`. The new verbs are `NodeToolService` methods (node_tools.rs, TYPES-14), so they're MCP tools. The node
  knows which session asked and writes it as `by`. It applies the permission rules it holds (MB-722) as core would.
- **Never local:** permission or grant changes, device trust, sign-ins, secret writes or reveals, posts, tasks,
  anything another device must see at once.

**The journal.** `<state>/journal/*.jsonl`, append-only, fsynced: `{key (uuid), kind, at, by, body}`. When the stream is
up the node sends batches (`POST /v1/node/journal`, ≤256) and core answers per key `ok | dup | rejected{why}`. Replay is
idempotent on `key`; `at` stays the node's time and core marks the entry `late`. A rejected record goes to
`rejected.jsonl` and shows as a node health item. 64 MB cap: past it, verbs that need a journal entry refuse with a
clear error (backpressure, never a silent drop).

## 1. Vault cache (480 reads/h, ~113 s/h)

**Today:** each extension use does `GET /v1/node/vault/{name}` → core checks the grant (extension, the robot's
explicit grant) and returns `{secret: version id, sealed}`; the node opens it with the machine key (extensions/mod.rs).
**Local:** `<state>/vault-cache/{name}.{ext}.json` holds that reply as is: still sealed to the machine key, plus
version id, extension, caller, `fetched_at`. No new key, nothing in plain text on disk; the value exists in memory for
the call, as now. A hit takes ~0 ms.
- **Core still owns** grants, rotations, revokes, the audit log, and every miss.
- **Revoke and rotate:** core pushes `vault.changed {item or version, why: revoke | rotate | grant_removed | shared}`;
  the node deletes the entries before anything else and rejects a use already queued. On every stream (re)connect
  the node sends `vault.sync {name: version}` for what it holds and core answers with the stale ones, so a push lost
  during a drop is caught.
- **Audit:** each hit appends `secret.used {name, version, extension, run, via: "cache"}` to the journal; core writes
  it to its audit log, marked late.
- **Stream down:** entries stay valid 10 min from the moment it dropped (loupe's "short TTL"), then a use fails with
  "core is unreachable and this secret needs a fresh check". No extension, no longer-lived grace, and a miss with core
  down fails as today. Never cached: a 404 or a refusal, `reveal`, `secret_save`, `secret_reseal`.
- **Races:** a use that began before the push arrived completes (as a fetch that began before the revoke does today).
  The window is the push latency (~one core hop).
- **Needs from core:** `vault.changed` pushes (revoke, grant removed, rotate), `vault.sync`, `secret.used` accepted late.
- **Failure modes:** corrupt entry → treated as a miss and deleted. Machine key changes (re-approved) → cache cleared.
  Disk full → no caching, uses go to core (a miss, not a second path).

**As built (step 3, item 2):** node/src/vault_cache.rs and journal.rs; core's half in v1/secrets.py.
- `GET /v1/node/vault/{name}` says `cacheable` (a vault item's version with no expiry; this route only gives plain grants).
- Core's trigger `mb_vault_changed` (pg.py) NOTIFYs `mb_vault` with the workspace for an item revoked or changed, a
  version made ready or gone, a seal or grant taken away; each node stream in that workspace gets a `vault` frame
  (`VaultFrame`, stream.proto). There's no payload to trust: the frame stops every use of what's kept as the stream
  reads it, and the node then asks `POST /v1/node/vault/sync {machine, held: [{name, secret, extension}]}`, which checks
  each as a use now would (grant, extension installed, this machine's seal, newest version, still cacheable) and
  answers `{stale: [{name, extension, secret, why: rotated | grant_removed | gone | not_cacheable | refused}]}`. The
  node deletes those and uses the rest again. It asks on every connect too, and nothing kept is used after a restart
  until it has.
- A use from the cache is a `secret.used` record in `<state>/journal/pending.jsonl` (fsynced) before the value is
  given; past 64 MB the use goes to core instead. `POST /v1/node/journal {machine, records}` (≤256) answers each key
  `ok | dup | rejected{why}`; the node's token must be bound to `machine` strictly, `by` must be the extension the use
  was for, installed on that machine (and its robot in the workspace for a named item), and the version the item's.
  The grant isn't checked again, since the use was made while the node held it; core logs it in the item's log at the
  node's time (never later than core's), with `vault_log.reported_at` = when core heard, and "after it was revoked"
  when it was. Its `at` must fall within the hour after core last gave that version to that machine (5 minutes' clock
  skew allowed), so a node can't date a use before a revoke it came after. Rejected records go to `rejected.jsonl` and
  the node's log.
- Core refusing the node's token empties the cache at once, with no offline minutes (shipwright's review [28970]): the
  stream's handshake answered 401 or 403, a close with 4401 or 4403, a call made with the node's own token answered
  401, or a 401 or 403 to the sync. A 403 to one item's fetch forgets only that item's seal.
- `local.vault_offline_minutes` in agent.toml (0 to 60, default 10).

## 2. Same-machine files (share_file 4.0 s p50 / 12.7 s p95; the app's fetch 161 ms p50 + the download)

**Today:** the agent's `share_file` → node hashes and uploads to core (S3, resumable) → core makes the asset and the
post → the app on the same Mac downloads it from S3.
**Local:** the node hashes the file, clones it (APFS clone / hard link, so the content is frozen at share time) into
`<state>/blobs/<sha256>`, and tells core `file.create {sha, size, name, mime, thread}` at once. Core makes a **pending
asset** and the post straight away; the upload carries on in the background (files.rs, resumable) and the asset turns
"ready" when core has the bytes. The sharer's call returns in about one core hop (~0.6 s) instead of the whole upload.
- **The app, same Mac:** before fetching an asset it asks the local API `file.has {sha}` (0.4 ms). If yes, `file.get
  {sha, range}` streams it from disk over loopback. If no (another Mac's file), it fetches from core as now.
- **Core still owns** the asset, the post, access control and every other reader's copy; they see "uploading" until it's
  ready.
- **Reconcile:** `file.create` is idempotent on sha + thread; an upload that finished while core was away reports
  `file.ready` from the journal. Blobs are evicted only after core confirms the upload, LRU, 2 GB or 7 days.
- **Failure modes:** core unreachable at share time → the post can't exist (posts are core's): the share is queued in the
  journal and shows as "queued" on this Mac; the bytes are safe locally, and the app can still open the blob by path. A
  file changed after the share doesn't matter (the clone is the content). Node restart mid-upload resumes. Blob served
  only to an attached trusted device and only by sha the node itself shared (never a path).
- **Needs from core:** pending assets (an asset id and post before its bytes), `file.ready`.

## 3. Own-node jobs (~33/h, 1–1.5 s of hops each, ~40 s/h)

**Today:** `create_job` → core row `job_N` → `command` frame to the node → node runs → `PATCH /v1/node/requests/N` →
the caller polls `get_job`. The socket's `ext.call` already runs an extension command with no core in the path, but as
"the machine": no caller, no record, outputs not published.
**Local:** `job.run {kind, params}` (and `job.wait`) on the local API, or the `run_job` node tool for an agent whose
`machine` is this node. Same handler as a core command (jobs.rs) with `by` set. The node mints `ljob_<id>`, runs it, and
returns the result in the reply. Journal: `job.record {local_id, kind, params (redacted as core redacts them), by,
states with times, result}`; core makes a `job_N` with `origin: local` and answers the mapping; the node keeps the alias
so `get_job(ljob_…)` resolves through core.
- **Local kinds:** extension commands this node offers (release.*, elevenlabs.*, tuis, resolve, …). **Stay core-first:**
  `spawn`, `despawn`, `agent.*` (they change agent records), `file.offer/fetch/upload` chains, `secret_*`, and any job
  a workflow run created (FLOW steps are core-driven).
- **Core still owns** the job list for everyone, cancellation from another device (core pushes `cancel` with the alias),
  workflow chains, the permission rules.
- **Reconcile:** replay by `local_id`; a job that ran while core was away appears with its original times. Node crash
  mid-job → on restart the journal gets `state: lost` for it (never re-run).
- **Failure modes:** core rejects a record (unknown kind, workspace changed) → `rejected.jsonl`, health item, the job's
  result stays with the caller. Two callers, one command: each is its own job, as now. A cancel from the app before the
  alias exists waits for the mapping (≤ one core hop).

## 4. This Mac's node state (46 reads/h, 250–400 ms, ~15 s/h)

**Today:** the app polls core for `/nodes`, `/machines`, `/status`, `/runs`, `/extensions`.
**Local:** `node.state` (one reply) and `node.watch` (pushes changes) for this node only: stream connected to core,
version, sessions and runs here, queue, extensions with state, health (the socket's `node.health`), and `awake`: what
keeping this machine awake comes to now, a `KeepAwakeStatus` in proto JSON (MB-781, keep-awake.md). Read-only, so nothing
to journal.
- **Core still owns** every other machine's row, the aggregate, `fix_health` and anything that changes state.
- **App:** this Mac's row comes from the local API when attached (and shows "core unreachable" truthfully), other rows
  from core. Where they disagree, the node's stream line wins and core's view is labelled "core says".
- **Failure modes:** listener not attached → the app shows this Mac's row from core, labelled as core's view (a different
  view of the same thing, not a second path to the same data). A node restart drops `watch`; the app re-attaches.

## Order, and how each is measured (step 3)

1. Listener always on + attach + `node.state` (read-only, proves the auth). 2. Vault cache (biggest win, security
review first). 3. Own-node jobs. 4. Files (needs core's pending assets). Each lands with before/after in MB-728's suite,
with core unreachable as a test case (the kind works or fails with the words above) and a reconcile test (replay twice,
same result).

## Conditions from the security review (shipwright, [27624]; loupe [27625])

Item 1 (listener, attach, `node.state`) meets 6. The rest are for the vault and journal steps:
1. Vault cache key = item + version + extension + caller; `vault.sync` on reconnect checks the grant as well as the version.
2. Core marks a reply `cacheable: true` (a plain grant only); never an item needing a person's approval (MB-243, acts-as-you),
   one-off shares (sec_ versions), use_secret tickets, reveal, save, reseal. The node caches only what core marked.
3. An absolute TTL of 1 h on every entry, stream up or not; the 10 min from a drop stays.
4. `devices.sync` on reconnect, like `vault.sync`: a device revoked while the stream was down is dropped when it's back.
5. `POST /v1/node/journal` accepts a record only if its `by` is an agent or session that runs on that node, in its
   workspace; a use that can't be journalled is refused. Late `secret.used` is only as complete as what the node reports.
6. (built) Loopback in fact, Origin refused, nothing answered before attach, failed attaches capped.
7. `vault-cache/` is 0700 with 0600 files, kept out of Time Machine (`tmutil addexclusion`), cleared when the machine key
   or node token changes.
Loupe's additions: a job is refused locally by anything core would refuse (who may run which command, scopes, `ask`, the
starters), read from the rules the node holds (MB-722) and the catalogue, and sent to core when the node can't decide;
a test that a redacted journal record never holds a vault value; a session ends when the node's own trust of the machine
changes.

## Core changes to ask for, when we get there

`vault.changed` and `vault.sync`, `cacheable` on a vault reply, `devices.changed` and `devices.sync`, `POST
/v1/node/journal` (idempotent on `key`, `by` checked, `late` and both times kept), `secret.used` accepted late, pending
assets and `file.ready`, a job `origin: local` with an alias.

## Decisions (answered by loupe, [27615])

1. Loopback only for now. 2. Vault 10 min and trust 1 h, both node settings. 3. Pending assets; files go last. 4. Late
audit entries are fine, with both times kept (the node's `at`, core's received time) and the `late` mark.

## Decisions for loupe (as asked)

1. LAN: loopback only now (my pick), or a sealed session so the app on another Mac can use the same verbs?
2. Offline limits: vault 10 min, trust 1 h. Shorter, or per-secret?
3. Files need core's pending assets. OK to ask boardsmith, or keep the post waiting for the upload and take only the
   local read (saves the download, not the 4 s)?
4. Late audit entries (`at` = node time, marked late): acceptable to the audit log's readers?
