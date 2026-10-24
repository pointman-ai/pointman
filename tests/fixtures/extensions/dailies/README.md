# Dailies

The folder publisher the Python node had built in (`src/messageboard/agent`: daemon.py's watching,
settling, workers, syncs, review notes and the `publish`/`rescan` jobs; publisher.py, media.py,
pages.py, sequences.py, state.py), as an extension. Publishing goes on once that node stops
(MB-191, thread 649 [4340]). It doesn't import `messageboard`: only the standard library, the SDK
(`pointman_extension`), and ffmpeg/ffprobe (plus sips and Quick Look on macOS) on the PATH.

## What it does

- **Watches** `root` (FSEvents on macOS through ctypes; elsewhere a poll of folders' modified times),
  with a full scan every `scan_interval`.
- **Settles:** a file is published once its size and modified time have held still for
  `stable_seconds`. Numbered frames (8 or more) wait for the render to pause and publish as one
  video (`seq/shot-####.png`). Files an HTML page loads are published with the page.
- **Publishes only what a sync covers** (create_sync on the board), posted in the sync's thread, as
  the Python node did. Nothing else publishes by itself.
- **dailies.publish** (core's `publish` job: share_file, `pointman push`): one file now, or a
  folder's files through settling. Params as the job has them: `path` (relative to `root`, or
  absolute under it), `caption`, `as_is`, `channel_id`, `thread_id`, `title`, `text`, plus `by` (the
  request's `created_by`) and `request_id`. With `request_id`, core posts it where the request asked, as
  whoever asked. Without one, the id is taken from a command id of the form `req-<n>`, as the Python
  host gives. Failing that, it posts `{channel_id, thread_id, title, text}` as the node.
- **dailies.rescan** (core's `rescan` job): a full scan and core's syncs, now.
- **dailies.syncs_changed** (a method, optional): the node saw core's syncs change; they're read at
  once rather than within 15 s.
- **Review notes:** each project's comments are written to `<project>/review-notes.md`, and each note
  is marked synced. Notes at a timecode on a Resolve timeline are left for Resolve's markers.
- **The Files tab's index:** the folder's file list goes to core after each scan that changed it.
- **Keeps the Mac awake** (caffeinate) while there's publishing to do (`keep_awake`).
- **Status:** event `dailies.status` carries `root`, `queue` (waiting, queued, active, published,
  failed), `failures`, `syncs`, `last_scan`, `baseline`, `last_error`, `watching`, `takeover`, and
  `allowed` (whether the node lets it publish from `root`). These are the Python heartbeat's dailies
  fields, for the apps' Mac tab.

Not here: 3D files (the Blender extension's `blender.preview`; `as_is` shares the file itself), and
Resolve.

## What it asks the node

It holds no token. It sends files to core through `files.publish`, and makes every other call to
core through `core.call`.

| Request | Params | Answer |
|---|---|---|
| `files.publish` | `{body}`: `/v1/node/publish`'s payload, each `files[]` entry with `file` (a local path) in place of `sha256`; `path` keeps core's meaning (a page file's place in its bundle) | core's answer (`asset_id`, `version_id`, `number`, `deduped`) |
| `core.call` | `{method, path, body?, gzip?}` | `{status, body}` |

The files are the originals under `root` and what it builds in its work folder (`<state_dir>/work/jobs`).

The `core.call` paths it uses:

| Method | Path | Why |
|---|---|---|
| GET | `/v1/node/syncs` | which folders publish by themselves (every 15 s, and on `dailies.syncs_changed`) |
| PATCH | `/v1/node/syncs/{id}` | `{"backfilled": true}` once a new sync's existing files are queued |
| PUT | `/v1/node/agent/index` (`gzip: true`) | the folder's file list for the Files tab |
| DELETE | `/v1/node/assets/{id}` | frames published one by one before they formed a sequence |
| GET | `/v1/node/notes?since=<t>&include_deleted=true&limit=5000` | notes changed since the last look |
| GET | `/v1/node/notes?limit=5000` | every note, for the review-notes.md files |
| POST | `/v1/node/notes/{id}/synced` | `{"info": {"notes_file": …}}` once a note is in its file |

## Settings

They match the Python node's `agent.toml` (and its defaults are the Mac's file today): `root`,
`ignore`, `extra_ignore`, `stable_seconds`, `scan_interval`, `auto_documents`, `video` (`height`,
`bitrate`, `audio_bitrate`), `rules` (`match`, `skip`, `video`), `notes_file`, `min_free_gb`,
`light_workers`, `keep_awake`. `root` must be inside `permissions.folders` (`~/Documents/youtube`),
because the node publishes nothing from elsewhere. `takeover` names the Python node's state.db, if
it isn't in the usual place.

## Taking over from the Python node

Its state lives in its own state folder (`state.db`, the same tables as the Python node's). On each
start it merges in the Python node's `state.db`. That's `takeover` if set, else
`<state_dir>/../../state.db` (where the Python node keeps it, around its extensions' folders), else
`~/Library/Application Support/message-board/agent/state.db` (`~/.local/state/…` on Linux). The
file is opened read only. It brings over:

- each file's row (size, modified time, status, asset), where the Python node's is newer than ours, so
  nothing it published is published again;
- its `baseline`: files older than it, which it never saw, count as seen;
- `sequence_published:*` and `notes_since`, and which notes it wrote out.

On this Mac that's 23,059 rows (1,130 published), read in about a second. Once the Python node stops
publishing, its rows stop changing and later starts bring nothing more.

**At the switch,** the Python node must stop publishing when this starts, or both publish the same
change. Today `dailies = false` in its agent.toml also turns off Resolve and the review notes it feeds
Resolve's markers from (daemon.py: `if not cfg.dailies: cfg.resolve = False`). So while Resolve stays
on the Python node, that node needs a switch that stops only its watching, publishing and its
`publish`/`rescan` jobs.

## Tests

`tests/test_dailies_extension.py`, through `pointman_extension_testing` with a stand-in node that
answers `files.publish` and `core.call`. It covers: a new image in a synced folder publishes (and one
outside a sync doesn't); a video still being written waits to settle; `dailies.publish` of one path
(posted as the request, a path outside refused, `as_is`); a restart doesn't republish; the Python
node's state is taken over; frames publish as one video; a page publishes with the files it loads.
