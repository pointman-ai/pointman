# Traces, in core (MB-669)

James, #pm-agents 23172 [23222]: "start storing those traces in core too, and make them searchable and integratable
with traces / live traces". [23223]: the trace extension becomes part of core. Trace (pointman-trace) read one
machine's run logs; core now keeps every machine's runs, from the node that ran each.

| Was (Trace 0.2.1, an extension) | Now (MB-669) |
|---|---|
| Each machine's Trace read its own `run-N.json` logs | Each node sends its runs' events to core as they happen (AppendRunEvents) |
| A `trace` pane per machine, merged in the apps (EXT-65) | `GetTrace`: one waterfall from every machine's runs |
| The `live` pane's list, a week of one machine's logs | `ListTraces`: a row per thread, every machine's |
| Searching needed the logs on that machine | `SearchTraces`: words and meaning over every run you may read |
| Patches to a pane as the log grew | `Event.run_events` to the streams whose `traces_held` names the trace |
| The log stayed on the machine | The gzipped log goes to the workspace's storage (AttachRunLog) |

## What core keeps (pg.SCHEMA)

| Table | What |
|---|---|
| `run_events` | A run's events in order, seq from 0 with no gaps: kind, model, tool, call, parent_call, request, text (16 KB at most, `cut` if longer), error, tokens, cost, ms, and `thread_id` when a board call names a thread |
| `run_logs` | Each run's gzipped log: a blob (sha256) the workspace has, its size, when |
| `run_event_batches` | Which seqs each `run.events` event brought; pruned with the event log |
| `run_summaries` | A finished run's totals in each thread it worked in, for the traces list |
| `run_turns` | A finished run's turns as GetTrace draws them, with its words and as its shape alone; dropped by any change to its events (statement triggers), and the worded ones of runs past trace_days by the hourly prune |
| `trace_outbox` | Events whose meaning goes to the search service (kind `trace`): prompts, text and thinking only |
| `agent_runs.machine` | The machine a run was woken on. A run from before it has its wake job's |

An event's words go into the words index as kind `trace` (its tool's name and its text), by trigger, as posts and
memories do. The meaning of an agent's own words (its prompts, text and thinking) goes to the search service too;
tool calls and results stay words alone, as a machine's month of them would take the service's CPU many hours. A run
deleted takes its events, their words, its log's row and its summary with it.

## The calls (`traces_service.proto`)

| Call | Route | Who |
|---|---|---|
| ListRunEvents | `GET …/runs/{run}/events` (page.after: a seq) | whoever sees the run's thread; the run's node |
| AppendRunEvents | `POST …/runs/{run}/events:append` | the node of the run's machine |
| AttachRunLog | `POST …/runs/{run}/log:attach` (sha256) | the node of the run's machine |
| GetTrace | `GET …/trace?thread=` or `?run=` | whoever sees the thread or run |
| ListTraces | `GET …/traces?days=` | anyone: threads they can see |
| SearchTraces | `POST …/traces:search` | anyone: runs whose words they read |

- **In order, once each.** A batch follows on from the run's last seq + 1. One that starts later is refused with 409,
  whose error carries `last`. A seq core has keeps its first copy, so a retry is safe. Gaps or disorder inside a
  batch are 422. Each answer says the run's `last`.
- **What it's doing.** A batch can carry the run's `activity` and `steps`, read from the same log lines, once they
  changed: kept as the run's while it's going, as `PATCH /v1/node/runs/{id}` keeps them. The node sends a traced run's
  first step by PATCH, at once, and its later ones this way, not a call each (VEL-9). A batch waits 2 s from its first
  event for more.
- **A log** is uploaded first (CreateUpload, the bytes, CompleteUpload: nodes may), then named by its sha256. Only
  bytes this workspace has are taken. A run's log isn't garbage-collected (`db.blob_in_use`).
- **Whose words.** A run's prompt, text, thinking, tool inputs and results are for the person whose agent it is
  (`oauth.person_of`: up its spawners) and the workspace's owners and admins. An agent reads as its person. Everyone
  else who sees the thread gets the shape: kinds, tools, timings, tokens, cost (`RunEvent.withheld`, no `text`). A
  waterfall's spans then have no input, output or details, and a sub-agent is named "Sub-agent". Each of those spans says
  `withheld`, its agent's and its sub-agents' too, so a mixed thread shows your agents' words beside others' shape.
- **Search** takes search's filters (`from:@agent`, `in:#channel`, `before:`, `after:`) and `is:<kind>`
  (`is:tool_result`), and fuses words with the service's meaning when it answers.

## The waterfall (server/traces.py)

pointman-trace's `runs.py`, `trace.py` and `history.py`, reading rows instead of a log. A run is turns; each turn is a
run span under its agent, with its model calls (grouped by `request`, their tokens counted once) and tool calls,
sub-agents' calls nested under their task by `parent_call`. A board call that names another thread moves the turn's
work there, so each thread's trace shows its part. Who the agent is, the thread that woke it and when it began and
ended come from `agent_runs`; spawners from `members.spawned_by`. A thread's trace is the runs woken in it and those
whose calls named it, over its last day of agent work unless `since` and `until` say otherwise. `compact` is the Live
form: agents and runs only. Spans' input and output (300 characters) come for those who read the words.

`tests/fixtures/traces` holds a run's log and the waterfalls pointman-trace drew from it (`make.py` makes both).
`test_traces.py` sends that log as events and checks GetTrace draws the same.

## Live

Each AppendRunEvents batch with something new, for a run still going, is a `run.events` event in the run's channel.
A finished run's batches (a backfill's) make none: an app reads the trace again with GetTrace on its `run.updated`. It reaches an app's stream
only while that stream's latest `traces_held` frame names the run or its thread (`TracesHeldFrame`, at most 50 of
each). It never reaches a long poll (ListEvents) and doesn't count towards a reader's gap. Its events' text is cut
to 2 KB, and withheld as ListRunEvents would withhold it from that person.

Pointman for Mac (`macos-next/crates/next-live/src/traces.rs`) reads a thread's newest page with `GetTrace {thread}`.
Scrolled up to its top, it asks for the day before the oldest work shown: `{since: until − 1 day, until: a ms before
it}`. When that day is idle it looks back a week, then a month, then over everything, and stops only when everything is
empty. Its stream's `traces_held` names the last 8 threads shown, and again after a reconnect. A `run.events` or
`run.updated` event for one of those threads asks for its newest page again, at most once a second, from where that page
first started. The app doesn't build spans from the events itself: the waterfall stays core's.

## How long they're kept, and deleting

James, 23172 [23403]: per workspace, 90 days by default, no limit for him; pointman.ai/privacy, "Agents' run records".

- **`Workspace.trace_days`:** 90 for a new workspace, 0 keeps everything. Its owners and admins change it with
  UpdateWorkspace (`PATCH /v1/workspaces/{workspace}`, an app's call, audited as `workspace.update` with the old and
  new values; `pointman workspaces update --trace-days N`). When the column came, the workspaces @james owns got 0,
  once, audited.
- **Hourly** (app.py's janitor, `typed/traces.prune`): in each workspace with trace_days > 0, a finished run older
  than that loses its events' text and its log (bytes dropped from storage unless something else has them), a
  batch to a transaction. Its shape and its summary stay. A running run keeps everything.
- **Deleting a thread's first post** (`board.forget_runs`) deletes its runs' events, summaries and logs at once, their
  words leaving the index and the search service by trigger, the logs' bytes dropped right after the commit (or by
  the next hourly pass). A run of another thread that only named it keeps its own. There's no call to delete one run.
