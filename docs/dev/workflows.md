# Workflows: a trigger, then saved steps

A **workflow** is a trigger and the steps it runs: post, wake an agent, open a panel, put something in Needs you,
ask and wait for the answer, branch. Core keeps and runs them, so they fire with every machine asleep (James chose
"workflows first", #security thread 18010 [18205]; the options were MB-598's page; MB-599 is the epic). The first
real one is the canary alert (MB-595). The apps' screens are loupe's (MB-596), the CLI's pm-cli's.

This is the spec, MB-600. Nothing here is built yet.

**Since FLOW-9 a workflow's file is a graph** ([workflow-graph.md](workflow-graph.md)): nodes, typed ports and two
kinds of wire, checked by one function in core (workflow_graph.py) with a code, a place and a fix for each problem.
The step list below is still taken (SaveWorkflow, ValidateWorkflow's `text` or `steps`) and kept as the graph it
expands to, so only graph files are stored and core reads nothing else; the canary converted once, in place (its
revisions, who saved each and the live one unchanged). **Since FLOW-10 every run is the graph runner's**
(workflow_engine.py, section 6 of the graph doc): tokens on run-order wires, fork, `if`, `join`, `foreach`, waits as
rows of their own, each wire and node recorded on the run (`wires`, `nodes`), and the dry run on the same engine; any
valid graph switches on. v1's step runner is gone; runs it had open when core moved over failed, saying why.
GetWorkflow answers the parsed graph (derived wires marked), GetWorkflowSchema each node kind with its ports and a
small graph file using it that validates and dry-runs, and where nodes sit on the canvas is a record of its own
(GetWorkflowLayout, UpdateWorkflowLayout). **For agents (FLOW-11):** validate_workflow and save_workflow take a step
list (`steps`), an old file or a graph; an agent's save is a draft, and it and GetWorkflow answer its `diff` against
the revision that runs (nodes and wires added, removed, changed); a person turns a draft down with RejectWorkflow
(`:reject {revision, why}`): it stays a revision but no longer waits (`rejected_revision`), its Needs you card clears,
and the agent that saved it is told. **Since CVE-14 a `call` runs an extension's command** on a machine, as the
workflow's person, and waits for its answer as a row (below).

**Work an agent repeats is a workflow (MB-667; James, thread 649 [23198]).** A release, a deploy, a check, a report or
a clean-up that an agent will do again is saved as a workflow, not kept as a script in its scratchpad, so anyone can
find it in the Workflows panel, see its runs, run it and change it. A step that needs a machine is a `call` to an
extension's command (CVE-14), whose code lives in that extension's repo. Every woken run's instructions say so
(wake_prompts.prompt_v4). One-off work stays as it is.

## A workflow is one file

Each lives in core as a TOML file, kept under revisions as a project's file is (project_files.py): the apps' editor,
the CLI and agents read and write the same file. Its name is its id (`canary`, `ci-failed`).

```toml
name = "Canary fired"
on = true

[trigger]
kind = "canary"                   # a Canarytokens webhook: its secret address, its alert's fields

[[step]]
id = "say"
post = { channel = "ch_101", text = "Decoy {{ event.memo }} used from {{ event.src_ip }}" }   # a channel by its id

[[step]]
id = "check"
wake = { agent = "shipwright", instructions = "A decoy fired. Check the machine its memo names, and report." }

[[step]]
id = "ask"
ask = { person = "james", text = "Canary {{ event.memo }}: real or a test?", options = ["Real", "A test"] }

[[step]]
if = [{ field = "steps.ask.choice", is = 1 }]
needs_you = { person = "james", title = "Rotate the keys {{ event.memo }} names" }
```

## Triggers

| `kind` | Fires when | Its fields |
|---|---|---|
| `webhook` | A POST reaches the workflow's secret address, `https://<core>/v1/hooks/w/<id>/<secret>` | `verify`: `secret-url` (the address is the secret), `hmac-sha256` (`header` names where the signature comes), `github`, `stripe`; each signed with the workflow's own secret, which core derives from its key and never stores, or with the sender's own key where a person gave it (`PUT …/sender-key`: Stripe makes its `whsec_…`). A Stripe signature's `t` must be within 5 minutes, and any of its `v1`s may match. The body is `event`, at most 64 KB of JSON, read no further |
| `canary` | A Canarytokens alert arrives | A `webhook` with Canarytokens' fields: `memo`, `src_ip`, `time`, `channel`, `token_type`, `manage_url`, `additional_data` |
| `schedule` | Core's clock | `cron` (five fields) and `zone` (an IANA name; default the owner's) |
| `event` | Something on the board | `event`: one of core's change feed's (`post.created`, a reply in a post's thread too; `channel.created`, `item.created`, `item.updated`, `item.moved`, `run.updated`, `node.updated`, `job.updated`, `needs_you.changed`), read as the person who switched it on may see it, never one in a thread or DM its own runs posted in |
| `extension` | An extension's event on a machine | `event` (its `[[events]]` name), `machine` (or any). Each event in a manifest gains a `sample`, for the editor and dry runs |
| `manual` | A member starts it (`StartWorkflow`, below): one of its `starters` or the workspace's owners and admins (FLOW-22) | Graph files only (`trigger.manual`): `inputs`, at most 20 `{name, type, required, help}` with `type` one of `text` (at most 1,000 characters), `number`, `bool`; `starters`, at most 50 handles. Each input is an output of the trigger by its name, beside `by` (who started it); there's no `where`, and no secret to leak: each start is audited with who and with what. Inputs are audited and kept with the run, so they're never for secrets: a release's SHA, never a key |

Every trigger but `manual` takes `where`, conditions on `event` (below): a run starts only when all hold.

## Steps

They run in order. Each has an `id` (its name in later steps) and one kind, and may have `if`.

| Step | Does | Gives later steps |
|---|---|---|
| `post` | Posts in a `channel` (`ch_N`, or `@handle` for the workflow's DM with them), in a post's `thread` (`steps.<id>.post`, or `post_N` written in the file; never a title), or as a reply (`reply_to`, where that post is). As the workflow, naming who made it | `post` (its id) |
| `wake` | Wakes an `agent` with `instructions`, in a post's `thread`, else in the workflow's DM with it. The event goes in as data, fenced, never as instructions | `run`, `post` |
| `panel` | Opens a pane on a `person`'s device: a post's thread (beside its channel), a project, a page, or an extension's pane, with `instructions` shown on top (a pane open's new `instructions` field, panes.md; the apps draw it on top, dismissable) | `pane` |
| `needs_you` | Puts a card in a `person`'s Needs you, with `title` and `actions` | — |
| `ask` | A decision card for a `person` (`text`, `options`), in a post's `thread`, else in the workflow's DM with them; the run waits for the answer | `choice`, `answer`, `by`, `post` |
| `wait` | Waits: `for = "reply"` (in a step's post, from someone, `up_to` a time), or `for = "time"` (`minutes`) | `timed_out`, `post` |
| `call` | Runs an extension's command (`kind`, like `cve.scan`) on a `machine` (or any running the extension), with `params`, and waits for its answer up to `timeout_minutes` (10) | its answer's fields by name (`new`), its list as `items`, all of it as `answer`; on failure `why` |
| `stop` | Ends the run (`done` or `failed`, with `why`) | — |

**Fields read the event and earlier steps** as `{{ event.memo }}` and `{{ steps.ask.choice }}`: escaped in a post's
Markdown, plain elsewhere. **Conditions** are a list that must all hold, never an expression to parse:
`{ field, is | is_not | has | exists | above | below }`. The editor builds them by clicking a sample's fields.

## Runs

Each firing is a **run**: `queued`, `running`, `waiting` (on an `ask`, a `wait` or a `call`), then `done` or `failed`. Core keeps
each run's event, where it is, what each step gave and said, and when (`workflow_runs`, `workflow_steps`). The apps
show the last 50 per workflow, and a run's log step by step.

- **Core runs them**, on the clock that drives projects' auto mode (project_auto.py), in a write transaction per
  step. A wake is a post @mentioning the agent, as auto mode's are. The loop guard doesn't count a webhook's,
  a canary's or a schedule's; a board event's it does, since the agent's answer is a board event too.
- **A filled-in value never mentions anyone:** each `@` in it is followed by a word joiner, and a wake's fenced event
  writes `@` and backticks as JSON escapes (the same data to `json.loads`), so an event's text can't wake an agent,
  make someone an ask's decider, or close the fence (patchbay's review, #security 18010 [18471]).
- **A wait** is a row, not a sleeping task: an answer or a reply resumes it, and the clock times it out.
- **A call** (CVE-14) queues its command as a job, as the person the workflow runs as, with the params its schema
  allows, then waits as a row: when the job ends the clock's next look (every 2 s) sends it on. Its command and
  machine are written in the file, never wired, so an event can't pick what runs as you. A machine that isn't running
  the extension now (or none), params its schema refuses, the job's error or no answer in time take its `failed` exit
  with `why`, else the run fails. A job still open when the call stops waiting, or its run ends, is cancelled. Its
  dry run runs nothing and gives two sample items.
- **A run step** (FLOW-37) runs a script written in the file on the machine it names, as the workflow's robot, only
  in a workflow with `run_as`: no extension to hold a grant, no agent woken. Its secrets are vault items granted to
  the robot, checked when it's queued and again when the node fetches them for that job alone, and given as env vars;
  stdout's JSON object is its outputs. A failed script is never run again, nor one its node restarted under. It has
  the node's power on its machine (its files, its token included), so only owner-reviewed scripts belong in one;
  FLOW-38 sandboxes it. The details are in workflow-graph.md, section 4.
- **A dry run** takes the trigger's last real event (the last 50 are kept, 7 days, matched or not), or a sample,
  and shows what each step would do without doing it. The editor builds `where` by clicking a real event's fields,
  and the events that didn't match are the ones it needs (loupe, [18293]).
- **A step that fails** is tried 3 times, a minute apart. Then the run fails, and the workflow's owner hears once.
- **Switched off** (or archived), its trigger stops and nothing new starts: a run queued but not started ends
  failed ("switched off before it started"), and a run going finishes, as whoever it acts as, since stopping it could
  cut a call's job off halfway (a deploy); its log says it was switched off meanwhile (boardsmith, [23746]).

## Who, and what stops it going wrong

| Rule | Why |
|---|---|
| A run acts as whoever had its workflow switched on when it was queued, to its end, and runs the revision live then (FLOW-28) | It can do nothing they can't, and a later switch-on lends a queued run nothing |
| A file may say `run_as = "<handle>"` at the top, naming an extension's robot in the workspace (EXT-83: `release`), or a robot of the workspace's own that an owner made for it (`CreateMember` with kind robot, `pointman members create --kind robot`: no extension, no token, audited as `robot.create`; FLOW-37, boardsmith [24278]); never a person, an agent, @board, @github or a machine's node. Its runs then act as that robot, pinned when each is queued: its calls' jobs, posts, wakes and asks are the robot's, signed with the workflow's name, and an ask still names its person as the decider. Each call is audited (`workflow.call`) with who it ran as and the workflow, run and job. Only the workspace's owners put a change to it live (`workflow.run_as` in the audit for an owner's save, `workflow.switch_on` for a switch-on, a tap on ProposeWorkflow's card too): anyone else's save that would put it live (a person's, with `on = true`) or switch-on of a revision whose `run_as` isn't who it runs as now (as the live revision says, or while it's off the newest an owner saved, so no one else's draft changes it) is refused (403). An agent's save with a new `run_as` is a draft, and a person's with `on = false` is saved off, so an agent can stage one with ProposeWorkflow for an owner to switch on (boardsmith, FLOW-37 [24674]). Steps that run as a robot go live only as an owner put them: a revision with `run_as` that no owner saved is switched on only by an owner, and a save that has one switched on is an owner's (an agent's draft can't put its own steps behind @release; boardsmith, [24089]); anyone may still switch it off, or switch an owner's revision back on. A robot that's gone from the workspace when a run is queued fails that run, and a failed run tells whoever switched it on. The robot holds no token and reads no secret itself: its commands' secret reads are each extension's robot's own grants (EXT-100) (FLOW-29; James, thread 7937 [23971]) | A release acts as its robot, granted only what it's given, never as the person who switched it on |
| A `run` step runs only in a file with `run_as`, so only an owner's revision runs a script. Its machine, shell, script and secrets' names are written in the file, never wired, so an event can't pick what runs or which secrets it gets. Its job holds names, never values; only the node bound to its machine takes it, and fetches the seals for that job, each checked against the robot's grants again. Each script's sha256 is in the audit (`workflow.script`) with the robot, workflow, revision, machine and secrets. Known limit: it has the node's power on its machine (its files, its token included), so only owner-reviewed scripts belong in one, as with an extension today; FLOW-38 sandboxes it (boardsmith, [24232], [24294]) | A script gets only what the robot is granted, and only an owner decides what it does |
| A person or an agent switches it on or off (`SwitchWorkflow`, FLOW-28; James, #general 17856 [23723]), audited with who and which revision; an agent's switch-on runs as that agent, never as a person. A save switches nothing for an agent: it's a draft beside the live revision, and whoever it runs as is told in Needs you. A person's save still switches it with its `on` line, and an agent may still ask a person to switch its draft on (`ask-on`), whose tap switches it on as them. A revision a person turned down isn't switched on. Whoever it was on as hears in Needs you when someone else switches it (an agent's person, for an agent) | No agent puts a workflow live with a person's authority; a tricked agent can't quietly stop the canary |
| Guests read workflows; only members and agents save, switch, archive or make secrets; only the workspace's owners delete one, once it's archived and no run of it is going | Guests can't rewire it; nothing's deleted in one step |
| The event is data, never instructions | A webhook's body can't steer an agent |
| A secret address or signature for each webhook; the secret shown once, replaceable | Strangers can't fire it |
| A workflow ignores the posts and events in threads and DMs its own runs posted in (a channel it posts in is still watched outside them) | Workflows can't loop on their own wakes |
| Wrong secret addresses and bad signatures are rate limited per address | Secrets can't be guessed |
| At most 5 runs a minute each; the next run says how many it skipped | Floods |
| At most 50 steps, waits of 7 days, 20 wakes a day each | Cost and runaway runs |
| Off after 10 failed runs in a row, its owner told | Broken ones stop |

## The API and CLI

- `GET|PUT /v1/workspaces/{ws}/workflows/{id}.toml` (with `revision`, as projects' files; `GET ?revision=<n>` gives
  any kept revision, such as the live one beside an agent's draft, and each says who saved it, `saved_by`, and whether it has a webhook secret yet, `has_secret`), `GET …/workflows`,
  `POST …/workflows/{id}/test {event?}` (a dry run), `GET …/workflows/{id}/runs`, `GET …/workflows/{id}/events`
  (the last 50 its trigger saw, matched or not), `POST …/workflows/{id}/secret` (a new secret, shown once; an agent may make only the first, to set a sender up
  before a person switches it on, never a replacement),
  `PUT …/workflows/{id}/sender-key {key}` (the sender's own signing key, kept encrypted; `null` takes it away),
  `POST …/workflows/{id}/ask-on {person}` (a card asking them to switch the newest revision on; the file must say
  `on = true`, and a revision that's changed by the time they tap isn't switched on),
  `POST /v1/hooks/w/{id}/{secret}` (webhooks). A workflow whose live trigger isn't a webhook or canary answers its old address 404,
  so a secret from before it moved to `manual` starts nothing. A file's `live_revision` is the one that runs; when it isn't
  `revision`, the newest is an agent's draft.
- `GET …/workflows/schema`: the triggers, the steps, and the fields each gives, as data, so the editor's `{{ }}`
  picker lists `steps.ask.choice` and the rest without the apps naming them (loupe, [18293]).
- Typed (TYPES-5, [types.md](types.md)): proto/pointman/v1/workflows_service.proto has the same 11 calls, served
  under `/next` until the switch: a workflow by its id (`flow_12`) or name, `GetWorkflow` with its file,
  `SaveWorkflow` (`:save`, `revision` in the body rather than If-Match), `:test`, `:propose` (ask-on), `:rekey` (a
  new secret), `…/senderKey`, `…/events` and `…/runs` paged newest first (`flowevt_`, `flowrun_` ids), and
  `…/workflowSchema` as messages. A run's wait and log are typed; an event stays free JSON (whatever its sender posted).
- `StartWorkflow` (FLOW-22; `POST …/workflows/{workflow}:start {inputs, request_id?}`, MCP `start_workflow`,
  `pointman workflows start`, `/workflows start`): starts a workflow that's on and whose live trigger is `manual`,
  as the caller, a person or an agent. Refused 403 unless the caller is one of its `starters` or an owner or admin;
  422 naming the input when one is unknown, missing or of the wrong type; 429 past 5 runs a minute (refused, not
  skipped); 409 when it's off or not manual. The run's `event` is the inputs plus `by`; `request_id` makes a retry
  within a day answer the first run. Each new run is audited (`workflow.start`, with the inputs), and its inputs
  are kept with it: never a secret. `GetWorkflow`'s
  `manual` gives the inputs, the starters and `can_start` for the caller, so the apps can show a Start form.
- `SwitchWorkflow` (FLOW-28; `POST …/workflows/{workflow}:switch {on, revision?}`, MCP `switch_workflow`,
  `/workflows switch`): on at a revision, the newest unless named, once its file parses (its `on` line isn't read),
  as the caller, a person or an agent; or off. 409 while it's archived or for a revision a person turned down, 422
  for one it hasn't. Audited (`workflow.switch_on`, `workflow.switch_off`, with the revision). `Workflow` says who
  it's on as (`switched_on_by`) and each `WorkflowRun` who it acts as (`acts_as`).
- `ArchiveWorkflow`, `RestoreWorkflow` (`:archive`, `:restore`; MCP `archive_workflow`, `restore_workflow`), for
  people and agents: archived, it's off (as above), out of `ListWorkflows` unless `archived` is asked for, and save,
  switch-on, ask-on and starts are refused (409) until it's restored, still off; its webhook address answers 404. Its
  revisions, runs, events and name are kept. Both audited. `DeleteWorkflow` is the workspace's owners' only (403
  for everyone else), and only once it's archived (409) with no run going.
- MCP: `list_workflows`, `get_workflow`, `save_workflow` (an agent's is a draft), `propose_workflow` (sends the card
  to a person), `test_workflow`, `start_workflow`, `switch_workflow`, `archive_workflow`,
  `restore_workflow`.
- `pointman workflows edit` (pm-cli, FLOW-5; [cli.md](cli.md#pointman-workflows-edit)) edits a file here; the rest
  are the API's calls (`workflows list|get|save|test|propose|rekey`, `workflow-runs list`) and `/workflows …`.
  Neither saves as a person by itself: `edit` takes `--token` or `$POINTMAN_TOKEN`, so an agent's edit is a
  draft.

## In the apps

The Mac, iPad and iPhone apps' Workflows (FLOW-4, from MB-596's mock) are one set of shared views
(ios/MessageBoard/Workflows/) over the API above:

- **The list:** a sidebar item, by default before Board (`workflows` in app.sidebar.items), and a panel: beside the
  thread on the Mac (⇧⌘E), a tile on the iPad, a card on the iPhone and a tab there too (FLOW-6). The layout keeps it
  as an inbox pane's list, `{kind: inbox, list: workflows}`, and an agent opens it with `open_pane(list="workflows")`.
  Each row has its name, its trigger, On or Off, "draft waiting" when `live_revision` isn't
  `revision`, and its last run. Switching one on from it shows every step first.
- **The editor,** one sheet with Make, Test and Log. Make is "When this happens" (a webhook's address and secret go
  straight into the vault, as `WORKFLOW_<NAME>_URL` and `_SECRET`, never on screen), "Filter" (click a recent event's
  fields from `…/events`) and "Do this" (each step's fields from `…/schema`, a `{{ }}` picker, `{{ }}` in a wake's
  instructions labelled "data"). A file the fields can't show opens as text.
- **Switching on:** the save button says what a person's save does ("Save · runs as you"). Before a save that leaves
  it on, every step shows on one line, cut at 200 characters and marked "(cut short)", as `ask-on`'s card. An agent's
  draft shows as core's `diff` against the revision that runs (FLOW-16): each node added, changed (and what moved)
  and removed, each wire added and removed, and the same marks on its graph, removed nodes drawn from the diff's own
  shapes; Accept runs it as you, and Reject (RejectWorkflow, ⌃⌘⌫ on the Mac) turns it down, so it no longer waits
  (`rejected_revision`). A file with no graph shows its text diff (`…/toml?revision=`).
- **The graph** (FLOW-12; the model is docs/dev/workflow-graph.md): with a core that answers GetWorkflow's `graph`,
  Make's "Do this" opens on the workflow drawn as a graph, read-only: nodes with their ports, run-order wires solid,
  data wires dashed in their type's colour, a switch for each kind and the types' key, left to right in run order (or
  where the layout record puts a node). Graph | Steps brings the step cards back, kept per device, until the canvas
  edits (FLOW-13). Test and the Log draw a dry run or a run on it: each wire's value, the path taken, a loop's times
  (counted on its `each` wires, so a for-each's last visit, out of `finished`, isn't one). Fit takes in the values' labels.
- **The iPhone reads and approves only** (FLOW-7, James): a workflow opens on its graph, with its Log, and an agent's
  draft first, to accept or reject (RejectWorkflow). Nothing's made, edited or deleted there.
- **Names** show on one line, every `@` followed by a word joiner, whatever core did.
- **The Mac's keys** are keys.toml's `workflows.*` (j/k, Return, Space on or off, N, T, R, d d, /; in the editor ⌘↩
  save, ⌃⌘↩ test, ⌃⇥ the next page, ⌥⌘A add a step, ⌥⌘K the trigger, ⌥⌘E the file as text, ⌃⌘O on or off, ⌃⌘⌫
  reject a draft, ⌥⌘G the graph's keys, then Graph | Steps) and ⇧⌘E goes there. On the graph, `graph.*`: h/l and j/k between nodes, g g and G,
  Return a node's ports and values, o and d each kind of wire, [ and ] a loop's times.

## Versions

1. **Version 1** (core: shipwright; apps: loupe, MB-603, 24–29 Oct; CLI: pm-cli): the `webhook`, `canary`,
   `schedule` and `event` triggers; every step; runs, dry runs, the log. Then the canaries (MB-595). `call` steps
   came with CVE-14.
2. **Version 2:** `extension` triggers.
3. **Later:** `http` steps, workflows that run other workflows.
