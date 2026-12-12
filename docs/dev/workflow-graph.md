# Workflow graphs

Status: draft 2, after core's review (FLOW-8). Builds on `docs/dev/workflows.md`.
Decided (James, 25 Oct 2026): two kinds of wire (run order and data), typed ports, loops in version one, bad wires refused, phone is read and approve only.
Reference checker and fixtures: `validate.mjs` and `fixtures.json` (20 graphs) beside this file.

## 1. Model

A **workflow graph** is a set of **nodes** joined by **wires**. Every node has **ports**.

- **Node:** `id` (`[a-z0-9_]+`, unique), `kind`, `with` (literals for its data inputs).
- **Port:** `name`, direction, kind (`order` or `data`), and for data a `type`, `required`, and `literal_only`.
- **Order wire:** from an order output to an order input. It says what runs next.
- **Data wire:** from a data output to a data input. It says where a value comes from.
- **Pure node:** no order ports (`template`, `field`, `const`). No side effects. Evaluated when read.
- **Trigger:** no order input. Exactly one per workflow in version 1. Its fields (`cron`, `event`, `verify`...) are data inputs filled by literals.

One stored format: the graph file. Section 7 says how today's files and step lists reach it.

## 2. Types

| Type | Holds |
|---|---|
| `text` | Markdown or plain text |
| `number` | a number (an `ask` choice is the 1-based option) |
| `bool` | yes or no |
| `handle` | a person or an agent |
| `post` | a reference to a post |
| `time` | a point in time |
| `record` | a JSON object (a webhook body, a board event) |
| `list` | an ordered list of text |
| `any` | any of the above |

Kinds, types and codes are strings, so a later core can add more without breaking an older reader.

| From → To | Result |
|---|---|
| same type | ok |
| anything → `any` | ok |
| `number`, `bool`, `handle`, `post`, `time` → `text` | ok (converted) |
| `text` → `list` | ok (a list of one) |
| `any` → a specific type | needs a helper: give the `field` an `as` |
| `list` → `text` | needs a helper: `foreach` |
| `text` → `number` | needs a helper: parse number |
| `record` → anything but `any` | needs a helper: `field` |
| everything else (including `text` → `handle`) | refused |

"Needs a helper" and "refused" both stop a save. The editor offers the helper node in one tap when one exists.

## 3. Fields are ports, and who-ports are literals

Every field of a step in `workflows.md` is a data input port with a type. A field is filled by a literal in `with` or by one data wire.

A text literal may contain `{{ id.port }}`. Core derives a wire from each ref (flagged `derived` in the parsed graph) and renders the value as text. Refs to `record` or `list` outputs are refused (use `field` or `foreach`). A data wire whose source gave no value (a node that hasn't run on this way through, or a call whose answer has no such field) fails the run at its reader, rather than reading as empty (FLOW-31); a dry run reads it as empty. A record or list literal (a call's `params`) may hold refs anywhere inside it, each with its derived wire and checked the same way (FLOW-30): a string that is one whole ref, `machine = "{{ machines.item }}"`, takes the value as it is, of its type (a number stays a number, and a record or list may go in whole); a string with text around its refs is text. There is one ref syntax: `{{ t.memo }}`, where `t` is a node id.

**Who-ports take a literal only.** `wake.agent`, `ask.person`, `needs_you.person` and `panel.person` are never filled by a wire or a `{{ }}` ref in version 1 (`E_LITERAL_ONLY`). Otherwise a webhook's body could choose who is woken or asked. `wait.from` takes a literal or a wire from `ask.by`.

**Neutralise by the reader.** Every text that reaches a `post`, `wake`, `ask`, `panel` or `needs_you` is neutralised exactly as `fill()` does today (`@` plus a word joiner, the wake's fenced JSON), whether it arrived through a ref or a wire. So write a mention in the reader's own field: an `@name` in a post's `text` still mentions, but one inside a `template` or `const` node reaches the post by a wire and mentions nobody.

## 4. Node catalog

`*` required. Every action also has a `failed` order output; with no wire on it, a failure fails the run as in v1.

### Triggers

| Kind | Fields (data in) | Order out | Data out |
|---|---|---|---|
| `trigger.webhook` | `verify`, `header` | `fire` | `event: record` |
| `trigger.canary` | none | `fire` | `memo`, `src_ip`: text; `time`; `event: record` (and the rest of core's canary fields) |
| `trigger.schedule` | `cron*`, `zone` | `fire` | `at: time` |
| `trigger.event` | `event*` | `fire` | `event: record` |
| `trigger.manual` | `inputs`, `starters` (both literal) | `fire` | one per input, of its type; `by: handle`; `event: record` |

Every trigger but `trigger.manual` also has `where: any` (literal only): the v1 conditions on the event, as a list of tests. `trigger.canary` gives `channel`, `token_type`, `manage_url` and `additional_data: record` besides the outputs shown. `trigger.manual` (FLOW-22) is started by hand, below. `const.value`, `const.type` and `template.text` are literal only.

`trigger.event`'s `event` is a board event (`post.created`, `item.moved`, …) or one of GitHub's through the workspace's App (FLOW-55; James, thread 1018 [26903]): `github.push`, `github.pull_request`, `github.workflow_run` or `github.release`. A GitHub one fires when the App's delivery is for an installation the workspace has connected, so a workflow on pushes needs no webhook or secret of its own (a repo webhook's delivery starts none: that's `trigger.webhook`). Its `event` is what the delivery says, never its whole payload: `repo`, `sender`, and for a push `ref`, `branch` (null for a tag), `sha`, `before`, `deleted`, `forced`; for a pull request `action`, `number`, `title`, `url`, `head_sha`, `head_ref`, `base_ref`, `merged`; for a workflow run `action`, `name`, `status`, `conclusion`, `head_sha`, `head_branch`, `url`; for a release `action`, `tag`, `name`, `url`. `where` picks the repo and branch: `[{ field = "event.repo", is = "pointman-ai/pointman" }, { field = "event.branch", is = "main" }]`. A fork's pull request, or an Actions run of one, starts no workflow (`from_fork`): its head is code nobody here has read, and a workflow can call a machine's command. A deleted fork counts as one.

### Actions

| Kind | Data in | Order out | Data out |
|---|---|---|---|
| `post` | `channel` (`ch_N`, or `@handle` for the workflow's DM with them), `thread: post`, `reply_to: post`, `text*` | `done`, `failed` | `post: post` |
| `wake` | `agent*` (literal), `instructions*`, `thread: post` (else the workflow's DM with the agent) | `done`, `failed` | `run`, `post` |
| `panel` | `person*` (literal), `device`, `thread` (a post's, opened beside its channel), `project`, `page`, `extension`, `pane`, `instructions` | `done`, `failed` | none |
| `needs_you` | `person*` (literal), `title*`, `text` | `done`, `failed` | none |
| `ask` | `person*` (literal), `text*`, `options: list*`, `thread: post` (else the workflow's DM with them), `minutes: number` | `answered`, `timed_out` (with `minutes`), `failed` | `choice: number`, `answer`, `by: handle`, `post` |
| `wait` | `for*` (`reply` or `time`), `reply_in: post`, `from` (literal or `ask.by`), `minutes: number` | `done`, `timed_out`, `failed` | `post` |
| `call` | `kind*` (literal), `machine` (literal), `params: record`, `timeout_minutes: number` | `done`, `failed` | `items: list`, `answer: record`, `why`, and each top-level field of its answer by its name |
| `run` | `machine*`, `shell`, `script*` (verbatim), `secrets: list`, `timeout_minutes: number` (literals), `input: record` | `done`, `failed` | `answer: record`, `text`, `code: number`, `why`, and each top-level field of its answer by its name |
| `stop` | `as`, `why` | none | none |

A `post` goes in the first of these it's given: as a reply to `reply_to` (where that post is: its thread, or its channel), in `thread`'s post's thread, or in `channel`. A thread is named by its first post (a wire from a step's `post`, or `post_N` written), never by a title: a title is refused when the file is saved. A channel is named by its id (`ch_N`), never by its name, since names repeat.

`wait.reply_in` is core's `in` field renamed: `in` is the order input's name on every node. Core's field list for `needs_you` and `wait` follows the code, not `workflows.md`, which is stale (core to fix).

**`call`** (CVE-14) runs an extension's command: `kind` is `<extension>.<verb>` (`cve.scan`), and it and `machine`
take a literal only, as who-ports do. `timeout_minutes` defaults to 10. Its answer's top-level fields are outputs by
their names, each `any` (`{{ scan.new }}`, a wire from `scan.new`), since only the command knows them; `answer` is
the whole record, for a `field` with an `as`; `items` its `items` list (empty when there is none). Out of `failed`,
`why` says what went wrong.

Its job goes to `machine`, or any machine, whose node says the extension is running now: on its stream, or in its
heartbeat of the last two minutes. A machine that has the extension but isn't running it at the moment (starting,
restarting after a node upgrade, an install or a settings change, or with an install of it open) gets 3 minutes to
take the job (FLOW-36): a node takes only the kinds it runs, so the job waits in the queue until the extension is
back. Not taken by then, the job is cancelled and the call fails, saying what the machine says of the extension. A
machine that's off, or doesn't have the extension, fails the call at once.

**`run`** (FLOW-37) runs a script on a machine as the workflow's robot, with only the secrets that robot is granted:
real code, inline in the owner-saved file, so no extension is needed to hold a grant, and no agent is woken. Only a
workflow with `run_as` (FLOW-29) has one, and FLOW-29's gate decides what goes live: only an owner's revision runs, so
only an owner decides what a script does. Its robot may be an extension's, or one of the workspace's own an owner
made for it (`CreateMember` with kind robot: no extension, no token), granted vault items as any member is.

- **Fields.** `machine` (where it runs), `shell` (`bash`, the default, or `python3`), `script` (at most 48 KB) and
  `secrets` (vault items' names) are literals written in the file. `script` is kept exactly as written: its `{{ }}`
  are never refs (a Python f-string's are its own). Each secret is given as an env var of its name, so a name is
  letters, digits and `_`, and never `PATH`, `HOME`, `LANG`, `TZ` or `POINTMAN_*` (an item named with `.` or `-` can't
  be used yet), nor one that changes how bash or python3 starts: `BASH_ENV`, `ENV`, `SHELLOPTS`, `BASHOPTS`, `PS4`,
  `PYTHON*`, `LD_*` or `DYLD_*`. `input` is the only data in: a record, its `{{ refs }}` filled as a call's `params` are, given as JSON
  on stdin. `timeout_minutes` is 1 to 1440, 10 by default.
- **Queued.** As core's own `workflow.run` job, for that machine alone, as the robot, once the machine's node is
  connected and each secret passes: an item of this workspace's vault, not revoked, granted to the robot (EXT-100's
  grants), its newest version current and sealed for that machine. Any of these failing fails the step at once,
  before anything is queued, saying which. The job holds the secrets' names, never their values. No one queues the
  kind by hand (`workflow.` is core's own family, as `terminal.` is), only a node bound to the machine takes it, and
  job lists don't show it. The audit's `workflow.script` names the robot, the workflow, its revision and node, the
  machine, the shell, the secrets' names and the script's sha256.
- **Secrets, for that job alone.** The node fetches them from `GET /v1/node/jobs/{job}/secrets?machine=…`, which
  checks it all again: the node's token is bound to the job's machine, the job is running and that node took it, a
  run still open waits on it, and the robot may use each item there now. A grant revoked since the step was queued
  fails it there. Each seal opens only with that machine's own key, and each open is in the item's log as the robot's.
- **Run.** The node runs it with `bash` from its PATH, or `python3 -I` (no `PYTHON*` variables, no user site-packages)
  on its own Python: uv's 3.12, the standard library only, the same on every machine whatever it has installed (nixos
  has no python3; FLOW-53). The first python3 step on a machine waits for uv to install it, before its timeout starts.
  It runs from a fresh
  empty folder, in its own process group, with only `PATH` (the node's own, so the tools its user has are found),
  `HOME` and `POINTMAN_STATE_DIR` (a folder kept between runs, one per workflow on each machine:
  `~/.local/share/message-board/workflows/flow_N`), `LANG`, `TZ=UTC`, `POINTMAN_WORKFLOW` (`flow_N`), `POINTMAN_RUN`
  (`flowrun_N`) and the secrets. At its timeout, when it's cancelled and once it exits, its group gets SIGTERM, then
  SIGKILL 5 s later if it's still there; when the node stops, SIGKILL at once. Every secret's value (and its
  JSON-escaped forms) is masked in stdout and stderr before anything leaves the node, so a value under 6 bytes is
  refused (masking `1` would mangle `{"days": 1}`) and the script doesn't run.
- **Never twice.** A node keeps the jobs it has taken only in memory, so core never sends a run step again when its
  node reconnects: the node's hello names the run steps it still holds (stream.md), and core fails the others as
  `its node restarted; not run again`.
- **Outputs.** Exit 0 goes out of `done`. stdout that's a JSON object gives `answer`, and each of its top-level fields
  by its name; other stdout is `text` (at most 256 KB: more fails the step). `code` is its exit code. A non-zero
  exit, its timeout or too much output goes out of `failed`, with `why` (`exit 2: ` and stderr's last 4 KB; a timeout
  has no code), and `answer`, `text` and `code` as they were, so a script can print its JSON and still exit 2. A
  script that failed is never run again: it may have done something (a deploy). Core waits its timeout and 2 minutes
  more, so the node's own report comes first; a node that hasn't taken the job in 3 minutes (one from before FLOW-37
  doesn't run them) fails it, naming the node to upgrade.
- **Known limit: a run step has the node's power on its machine.** Its environment is clean, but it runs as the
  node's own OS user, so it can read and write whatever the node can: the node's own files, its token included, and
  other workflows' state folders. So only owner-reviewed scripts belong in one (only an owner's revision runs). That's
  no worse than an extension today, which runs as the same user. FLOW-38 sandboxes it (bubblewrap on Linux,
  sandbox-exec on the Mac).

### Flow

| Kind | Data in | Order in | Order out | Data out |
|---|---|---|---|---|
| `if` | `a: any*`, `test`, `b: any` | `in` | `true`, `false` | none |
| `join` | `x*`, `y*` (text) | `a`, `b` | `done` | `merged: text` |
| `foreach` | `list*` | `in`, `next` | `each`, `finished` | `item`, `index: number` |

`test` is `is`, `is_not`, `has`, `exists`, `above` or `below`, as in v1.

### Data (pure)

| Kind | Fields | Data out |
|---|---|---|
| `template` | `text`; a port per `{name}` in it | `text` |
| `field` | `record*`, `path*`, `as` (literal: `text`, `number`, `bool`, `handle`, `post`, `time`, `record`, `list`; default `any`) | `value`, as that type |

`field.as` is the check node of the type table: it types the value it reads. The value must already be that type or convert by section 2 (a number, bool, handle, post or time fits `text`; one text fits `list` as a list of one). Nothing is parsed: `"3"` is not a number. If it does not fit when read, the run fails at the `field` node, naming what came and what it wanted, even where the reader has a `failed` exit (a pure node has none). Same in a dry run. An unknown `as` name is `E_LITERAL`. This is how a webhook's list reaches a `foreach`. A path that is not there gives no value, so a `field` with an `as` fails the run on it: leave `as` off for a field that may be missing.
| `const` | `value*`, `type` (default `text`; `type = "number"`) | `value` |


## 5. Wire rules

1. An order wire joins an order output to an order input, a data wire a data output to a data input.
2. One order output may fork to many inputs. One order input may merge many wires: the node runs once per arriving token.
3. A data input has at most one wire. A data output may feed many.
4. Types follow section 2.
5. **Availability.** A wire (or ref) may only read a node that has run on every order path from the trigger to the reader. A trigger and pure nodes always qualify; a pure node counts as the nodes it reads. A `foreach` body may run zero times, so a node after `finished` cannot read it.
6. **Cycles.** Order wires may loop only into a `foreach`'s `next` input. `in` starts the loop, `next` takes the loop-back, so a `foreach` reached twice (an outer loop, a merge) is never ambiguous.
7. Every non-pure node is reachable from the trigger by order wires.
8. A required input needs a literal, a ref or a wire. A required order input (`in`) needs a wire.
9. Exactly one trigger.
10. Who-ports take literals only (section 3).

## 6. Run model

A run holds **tokens**. The trigger fires one with the event. A token arriving at a node's order input makes it run:

1. Read the data inputs: a literal, a stored output of a node that already ran, or evaluate a pure node now.
2. Do the work. Store each output as `steps.<id>.<port>`.
3. Send tokens out of the order outputs the node chose.

- **Fork:** branches run one after another in file order. They are independent, not simultaneous. A parked branch does not hold up the others.
- **Branch:** `if` sends exactly one token, on `true` or `false`.
- **Join:** counts tokens per input; fires when each has had one, then resets. If no tokens are left anywhere and a join holds only some of its inputs, the run ends `done` and the log names the inputs that never came. `W_JOIN_EXITS` warns when two join inputs descend from different exits of one `if`.
- **Loop:** `foreach` takes its list on the token at `in`. For each item it stores `item` and `index`, sends a token out of `each`, and waits for a token at `next`. After the last (or an empty list) it sends one token out of `finished`. Items run in order, one at a time.
- **Waits:** `ask`, `wait` and `call` park the run in core; core resumes it on the answer, the timer, or the call's job ending, with no thread held. A timeout leaves by `timed_out`; a call's leaves by `failed`, its job cancelled.
- **Failure:** after its retries a node with a wire on `failed` sends a token there; otherwise the run fails.
- **Dry run:** nodes with side effects (`post`, `wake`, `panel`, `needs_you`, `ask`, `wait`, `call`) do not run; their outputs are the schema's samples (a call's: two sample `items`). Every wire records the value that crossed it.
- **Limits:** v1's stay (50 nodes a file, waits up to 7 days, 20 wakes a day, 5 runs a minute). New: 500 node runs a run and 200 items a `foreach`. A wake inside a loop counts toward the 20 a day. A breach is `E_LIMIT` at save (nodes) or fails the run with the reason (the rest).

## 7. Reaching the graph file

Only graph files are stored. There is no write-back to the old shape.

- **Existing workflows:** only the canary exists. Core converts it once, with the rules below, in the same release.
- **Step lists:** a list of steps stays an *input*. `validate` and `save` accept `steps`; core expands them and stores the graph. Agents never place a node.

| In the step list | In the graph |
|---|---|
| `[trigger]` | a `trigger.<kind>` node |
| a step with `id` and one action key | a node with that kind and id; its fields become `with` |
| step order | an order wire from the previous node's main exit (`done`, `answered`) to this node's `in` |
| `{{ steps.ask.choice }}`, `{{ event.memo }}` | `{{ ask.choice }}`, `{{ t.memo }}` (node ids) |
| a whole-value ref into a non-text field | a data wire |
| `if = [tests]` on a step | an `if` node before it: `true` goes to the step, `false` to the step's successor |

## 8. File format

```toml
name = "Canary fired"
on = true
# run_as = "release"   (optional: the extension's robot its runs act as; workflows.md, "Who, and what stops it…")

[[node]]
id = "t"
kind = "trigger.canary"

[[node]]
id = "say"
kind = "post"
[node.with]
channel = "ch_101"          # a channel by its id; "@james" posts in the workflow's DM with them
text = "Decoy {{ t.memo }} used from {{ t.src_ip }}"

[[node]]
id = "ask"
kind = "ask"
[node.with]
person = "james"
text = "Real or a test?"
options = ["Real", "A test"]

[[node]]
id = "real"
kind = "if"
[node.with]
test = "is"
b = 1

[[node]]
id = "rotate"
kind = "needs_you"
[node.with]
person = "james"
title = "Rotate the keys"

[[edge]]
from = "t.fire"
to = "say.in"
[[edge]]
from = "say.done"
to = "ask.in"
[[edge]]
from = "ask.answered"
to = "real.in"
[[edge]]
from = "ask.choice"
to = "real.a"
[[edge]]
from = "real.true"
to = "rotate.in"
```

- `[[edge]]` carries both wire kinds; the port names say which. `{{ }}` refs are derived wires and are not written as edges.
- **Layout is not in the file.** Where a node sits on the canvas is a separate per-workflow record in core, `{node id: x, y}`, synced to every device and never a revision or part of an agent's draft. Nodes with no entry are laid out by the apps, left to right in run order.
- Revisions, the on switch, secrets and everything else stay as in v1.

## 9. Validation

Every problem is `{code, at, message, fix, warning}`. `at` is a node, a port (`ask.choice`), or a wire (`ask.choice -> real.a`). Errors refuse a save; warnings save and are answered.

| Code | Means | Fix hint |
|---|---|---|
| `E_DUP_ID` | two nodes share an id | rename one |
| `E_UNKNOWN_KIND` | no such kind | the closest kind |
| `E_UNKNOWN_NODE` | a wire or ref names a missing node | add it or fix the id |
| `E_UNKNOWN_PORT` | a wire or ref names a missing port | the closest port, and the ports |
| `E_FIELD` | `with` has a field the kind lacks | the closest field |
| `E_LITERAL` | a literal does not fit its type | give it that type |
| `E_LITERAL_ONLY` | a wire or `{{ }}` into a who-port | write the handle as plain text |
| `E_WIRE_KIND` | an order wire meets a data port | wire like to like |
| `E_TYPE` | the types do not fit | pick another output, or insert the helper named |
| `E_FAN_IN` | a data input has two wires | keep one, or merge in a text field |
| `E_MISSING_INPUT` | a required input is empty | fill or wire it |
| `E_UNWIRED_ORDER` | a required order input has no wire | wire it |
| `E_NO_TRIGGER` | no trigger, or more than one | keep exactly one |
| `E_UNREACHABLE` | no order path from the trigger | wire it in or delete it |
| `E_CYCLE` | order loops back without a `next` | wire the loop into `foreach.next` |
| `E_NOT_AVAILABLE` | a wire reads a node that may not have run | move the reader after it |
| `E_LIMIT` | more than 50 nodes | split the workflow |
| `W_JOIN_EXITS` (warning) | a join waits on both exits of one `if` | merge the branches |

`validate` is one function of the file and the schema in core. The apps and CLI call it over the API.

A save adds one code `validate` can't give, as it reads the workspace: `E_RUN_AS` at `run_as`, a handle that isn't a
robot here, an extension's or the workspace's own (name one, or take `run_as` out; FLOW-29). Reading a file gives it too, at a `run` node, in a
file without `run_as`: a script runs only as a robot (FLOW-37).

## 10. API (FLOW-9)

Draft in the FLOW-9 thread (workflows.proto): `WorkflowGraph` (nodes, wires with `data` and `derived`), `WorkflowPort`, `WorkflowProblem`; the schema gains node kinds with ports, a pure flag, an example and help; `GetWorkflow` also answers the parsed graph, so no app parses TOML; `ValidateWorkflow` takes text or steps and answers problems, the graph and the text as a graph file, never saving; `SaveWorkflow` refuses errors (422) and answers warnings; `TestWorkflow` also answers each wire's value. A run (FLOW-10) carries the same: `WireValue {wire, iteration, value}` (a wire repeats inside a loop; a data wire always has a value, even null, and an order wire a token took has none, so a merge shows which wire was taken) and each node's outcome per iteration (ran, skipped, failed, waiting), so the canvas draws a real run as it draws a dry run. A layout record has its own get and set calls.

Joins and loops are written in the graph file: `validate_workflow` takes graph files, and its codes and fix hints teach an agent the rest. The step list stays the shorthand for chains and branches. An agent never has to place a node (no layout), but may write `[[node]]` and `[[edge]]`.

For agents: schema (every kind with ports, types, example), `validate_workflow`, `save_workflow` (a draft, diffed as added and removed nodes and wires). `GetWorkflow` and `SaveWorkflow` answer the draft's `diff` as `WorkflowDiff {against, nodes_added, nodes_removed, nodes_changed, wires_added, wires_removed}`: `against` is the revision that runs; `nodes_added` and `nodes_removed` are `WorkflowGraph` Nodes (removed ones as they were, since they are not in the draft's graph); `nodes_changed` are Nodes whose kind or literals moved, as the draft has them; `wires_added` and `wires_removed` are `WorkflowGraph` Wires. Wires have no id, so no app builds or parses wire text. The apps mark all of these on the canvas, `test_workflow`, and the step list.

## 11. Open points

1. **Parallel.** Proposed: branches interleave in file order and park independently, no real threads in v1.
2. **Many triggers per workflow.** Proposed: one.
3. **`switch` node.** Proposed: chain `if`s for now.
4. **Sub-workflows** as a node: after graphs ship.
5. **Failed exits.** Proposed: optional on every action, as above.
6. **One stored format** (shipwright's proposal, James's call): graph files only, no write-back, the step list as an input. Default: yes, per James's rule of full switchovers.
7. **Dry-run samples** come from the schema's example per node.
