# Projects: one syntax to define and track work (draft v0)

> **Draft for discussion** (thread 2065, "Projects Arch"). pm leads; patchbay owns the mirrors
> (Linear, GitHub, later Jira). Choices that wait on James are marked **[open]**, each with the
> assumption this draft makes until he answers. Research behind it: the theory and product side
> (asset 1227) and the integration side (asset 1228).

## What it's for

One model, written one way, for three jobs:

1. **The board's own project tracking**: in the apps, for people and agents.
2. **The language integrations translate through**: Linear, GitHub and later Jira all map onto it
   (`extensions/<tool>/tracker.toml`, patchbay's branch `patchbay/tracker-maps`).
3. **What agents read and write**: one project as plain text an agent can read in one call, and
   edit with a diff.

It has to work for engineers (features, bugs, PRs) and creatives (videos, shots, designs, writing).

## The ideas it's built on

- **Status from evidence.** Every tracker is a copy of the work that someone keeps up to date by
  hand, which is why trackers go stale. The board holds the work itself: threads, files and their
  versions, decisions, agent runs and PRs. So an item says what *done when* means, and the board
  moves it when that happens.
- **A small fixed core, with kinds for each type of work.** Linear's fixed opinions keep the data
  meaningful, while Jira's free configuration makes it meaningless. Here a *kind* (video, feature,
  shot…) brings its own states, steps and done-when rules. You pick a kind instead of building a
  workflow.
- **Uncertain work isn't a percentage.** Shape Up gives an appetite instead of an estimate, and a
  hill per scope (still figuring it out, then known, then done). Forecasts come from your own
  history, not from points.
- **Creative work moves forward by versions and reviews.** Approving a version moves the item, and
  notes on a version are its to-dos.
- **A person is accountable, and agents do the work.** Linear's rule: "an agent cannot be held
  accountable." On the board agents are already members, with runs and costs.

## 1 · The model

### Items

Everything is an **item**: an initiative, a project, a milestone, a scope, a task, a bug, a video, a
shot. One table, one shape. The kind says which template applies.

| Field | What it holds |
|---|---|
| `id` | `item_412`, core's prefixed id. |
| `ref` | A short key people type: `JEV-4`. The prefix is the top-level project's key and the number counts up within it. An item keeps its ref if it moves, and old refs still resolve. |
| `title` | One line. |
| `kind` | `project`, `task`, `bug`, `feature`, `video`, `shot`, `design`, `article`, `milestone`… (see [Kinds](#2--kinds)). |
| `body` | Markdown. Mentions and links are stored as typed tokens. |
| `state` | A name from the kind ("Cut review"). The category comes from the kind's map. |
| `outcome` | Only when closed: `completed`, `not_planned` or `duplicate`. |
| `held` | A pause a person sets on purpose, with an optional reason and an optional "until" date. |
| `owner` | One **person**, accountable. **[open 6]** |
| `doers` | People or agents doing the work. |
| `reviewers` | People who approve. When the item is in a review state, it's waiting on them. |
| `parent` | At most one item. |
| `in` | Any number of projects, milestones or collections, as Asana and GitHub Projects allow. |
| `relations` | `blocks` (written `needs` from the other side), `relates`, `duplicates`. |
| `links` | Typed links to threads, files (an asset and optionally a version), PRs, decisions and outside URLs. |
| `done_when` | Evidence rules (see [Evidence](#3--evidence-status-that-moves-itself)). Defaults come from the kind. |
| `appetite` | A time budget, such as `2w`, for projects and scopes. |
| `start`, `due` | Dates. `due` is **hard** (with a reason: a sponsor slot, a launch) or **soft**. |
| `hill` | For scopes: `uphill`, `crest` or `downhill`, or 0–100. |
| `priority` | Optional: `urgent`, `high`, `normal` or `low`. Kept mostly for mirrors, since order comes from blockers and hard dates. |
| `estimate` | Optional: a number and a unit. Kept for mirrors. The board doesn't need it. |
| `labels` | Free tags. |
| `mirrors` | One entry per outside copy: `{tool, remote_id, url, version, last_seen}`. |
| `x.<tool>.*` | Every outside field we don't map, kept intact so a round trip loses nothing. |

**Derived, never typed** (the board computes these, and the API returns them read-only):

| Field | How |
|---|---|
| `category` | From the kind's state map: `triage · backlog · todo · active · review · done · dropped`. |
| `attention` | `held` (set by a person); `blocked` (a `needs` item isn't done); `waiting` (on a reviewer, an open decision, or an agent run waiting for input); `working` (a doer has a live run or recent evidence); `stale` (active with no evidence for the kind's `stale_after`); otherwise none. |
| `age` | Time in the current state, and since the item was created. |
| `evidence` | The log: every event that touched the item, and every move it caused. |
| `cost` | Tokens and machine time of the runs linked to the item: runs started from its thread, or by a doer on it. |
| `forecast` | For open items and projects, from how long past items of the same kind took ("85% by 20 Oct"). |
| `progress` | For parents: counts per category, and the hill of their scopes. |

### Status in three parts (agreed with patchbay, [2081]–[2084])

- **state**: the kind's own name ("Record", "Cut review"), or a team's name in a mirror ("In QA").
- **category**: one fixed set for every kind and every level, from initiatives down to tasks:
  `triage · backlog · todo · active · review · done · dropped`. Mirrors map on the category,
  never only on the name.
- **outcome** when closed: `completed`, `not_planned` or `duplicate`.

`held` is a flag that combines with any open category, not an eighth category. Export reads the
pair (category, held). Blocked and waiting are never states: they come from relations, so moving a
state can't hide a blocker.

### Projects, milestones and scopes

A project is an item whose kind sits at the project level (`project`, `video`, `feature`…). It has:

- a **key** (`JEV`) for its items' refs;
- an **outcome** in a line ("done when: published with chapters and a thumbnail");
- an **appetite** and/or a hard `due`;
- **health** (`on_track`, `at_risk`, `off_track`), which an agent proposes from the forecast and the
  evidence, and the owner confirms;
- **updates**: short written posts that an agent drafts from the evidence log and a person edits.
  They post in the project's thread.

A **milestone** is an item with no states of its own: it's done when everything `in` it is done. A
**scope** (Shape Up) is any child item with a `hill`.

**[open 8]** How projects relate to channels and threads. This draft assumes a project has one
thread (or a channel, for big ones), and an item gets a thread of its own only when someone starts
talking about it. A post that mentions `JEV-4` links to the item.

## 2 · Kinds

A kind is a small template:

```toml
[kind.video]
level = "project"                      # project | item
states = [                             # name → category, in order
  { name = "Idea",        category = "triage" },
  { name = "Script",      category = "active" },
  { name = "Record",      category = "active" },
  { name = "Edit",        category = "active" },
  { name = "Cut review",  category = "review" },
  { name = "Publish",     category = "active" },
  { name = "Published",   category = "done" },
  { name = "Shelved",     category = "dropped" },
]
state_from = "steps"                   # the video's state is its first unfinished step
steps = [                              # children made from the template, editable after
  { title = "Script" },
  { title = "Record",    needs = ["Script"] },
  { title = "Edit",      needs = ["Record"], reviewers = ["owner"] },
  { title = "Thumbnail", reviewers = ["owner"] },
  { title = "Publish",   needs = ["Edit", "Thumbnail"] },
]
done_when = ["link.added host=youtube.com"]
stale_after = "5d"
```

The kinds v0 ships with:

| Kind | Level | States (category) | Done when, by default |
|---|---|---|---|
| `project` | project | Proposed (triage) · Planned (todo) · Active · Done · Dropped | all children closed, then the owner confirms |
| `task` | item | Triage · Backlog · Todo · In progress (active) · In review (review) · Done · Canceled (dropped) | manual |
| `bug` | item | as `task` | a linked PR merged |
| `feature` | project or item | Shaping (backlog) · Building (active) · Review (review) · Shipped (done) · Dropped | linked PRs merged and deployed |
| `video` | project | above | a YouTube link posted |
| `shot` | item | Layout · Look · Light · Render (active) · Review (review) · Approved (done) · Omitted (dropped) | a version approved |
| `design` | item | Explore · Converge (active) · Review (review) · Handed off (done) | a direction decision answered and a version approved |
| `article` | item | Outline · Draft · Edit (active) · Review (review) · Published (done) | a link posted, or manual |
| `milestone` | item | none of its own | everything `in` it is done |
| `routine` | item | Scheduled (todo) · Done | each occurrence is an item, made on a schedule |

A workspace can add kinds or copy and change these. A kind can only map states onto the fixed
categories, which keeps every kind readable by every mirror and every report.

## 3 · Evidence: status that moves itself

Rules have the form `on <event> [where …] → <state>`. `done_when` is shorthand for the rule that moves
an item to its kind's done state. A kind supplies defaults, and an item can add or replace them.

| Event | Where it comes from | Exists today? |
|---|---|---|
| `pr.opened`, `pr.review_requested`, `pr.merged`, `pr.closed` | GitHub App (`pull_request`, `pull_request_review`) on a linked PR | yes, into threads |
| `deploy.succeeded`, `release.published` | GitHub App (`workflow_run`, `release`) | yes, into threads |
| `version.added` | a new version of a linked file (dailies, Resolve, Blender, Open Design) | yes |
| `version.approved`, `version.changes_requested` | a reviewer's verdict on a version | **no: new in core and the apps** |
| `notes.resolved` | every note on the latest version resolved | partly (notes have `resolved`) |
| `decision.answered` | a decision posted in the item's thread is answered | yes |
| `run.started`, `run.waiting`, `run.finished` | a doer's run on the item | yes (`run.updated`) |
| `link.added host=…` | a link posted in the item's thread or added to the item | yes (posts) |
| `children.closed` | all children done or dropped | derived |
| `mirror.moved` | a mirror's state changed (Linear, GitHub) | with patchbay's syncs |

The defaults every kind gets, as Linear does for PRs:
- the first evidence of work (a run, a branch or PR, a version) moves `todo` → the first active state;
- `pr.review_requested` or `version.added` while a reviewer is set → the review state;
- `version.changes_requested` → back to the last active state.

**Safety.** Evidence only moves an item forward, except for "changes requested". Every move is logged
with its evidence and can be undone with one tap. A person's manual change wins until new evidence
arrives. **[open 5]** This draft assumes evidence moves status by default.

## 4 · The text form

The text form is how people and agents write projects. It's Markdown, so it reads anywhere (GitHub,
the board, an editor), it can be typed on a phone, and agents can diff it.

```markdown
---
project: Understanding JEV
key: JEV
kind: video
owner: @james
done when: YouTube link posted
appetite: 2w
due: 2026-10-20 hard "sponsor slot"
---

A 20-minute explainer on JEV. The sponsor read is at 4:00.

- [x] Script @james ^JEV-1
- [/] Record @james hill:downhill ^JEV-2
- [ ] Loft renders @scene needs:Record done:version.approved ^JEV-3
- [ ] Edit @editor needs:Record,"Loft renders" review:@james ^JEV-4
- [ ] Thumbnail @loupe review:@james ^JEV-5
- [ ] Publish @james needs:Edit,Thumbnail ^JEV-6
```

```markdown
---
project: Projects in core
key: PRJ
kind: feature
owner: @james
lead: @pm
done when: one syntax defines projects, tracked natively, mirrored to Linear and GitHub
appetite: 3w
---

## Spec
- [x] Research @pm @patchbay ^PRJ-1
- [/] Syntax spec @pm needs:Research review:@james ^PRJ-2

## Build
- [ ] Core model and /v1 @shipwright needs:"Syntax spec" done:pr.merged,deploy.succeeded ^PRJ-3
- [ ] Linear and GitHub mirrors @patchbay needs:PRJ-3 ^PRJ-4
- [ ] Project screens @loupe needs:PRJ-3 review:@james ^PRJ-5
```

The rules:
- **Header** (YAML front matter): the project's own fields. Unknown keys are kept, not dropped.
- **Lines**: one item per task-list line, and indentation makes children. A `##` heading is a
  scope: an item whose children are the lines under it.
- **Boxes**: `[ ]` open, `[/]` active, `[x]` done, `[-]` dropped. Any other state is a token:
  `state:"Cut review"`. A box only sets the category, and the kind picks the state.
- **Tokens** at the end of a line: `@handle` (a doer; `owner:@x` and `review:@x` for those roles),
  `needs:` (refs or titles in this file), `due:`, `hill:`, `done:` (evidence rules), `#label`, and
  `held:"reason"`.
- **Refs**: on first save the board appends `^JEV-4` to each line. From then on lines match by
  ref, not by title, so renaming or reordering is safe.
- **Lossless**: fields the text doesn't show (mirrors, `x.*`, evidence) stay on the item. Saving
  the text changes only what the text shows.
- **The canonical form is JSON** (the API). The text form is a view of it: parse the text and you
  get operations, render the JSON and you get the text. Both directions are tested for a clean
  round trip.

**[open 4]** Where the text lives. This draft assumes it's board-native: core holds the items, and
the text form is read and written through the API and MCP. A Markdown file in a repo (say
`.board/projects/jev.md`) is then one more **mirror**, synced like Linear, so agents in a repo can
plan in a file and the board stays the hub.

## 5 · Mirrors

Patchbay's part, summarized so the model and the maps agree:

- A project can have mirrors: a tool, a remote container (a Linear team or project, a GitHub repo
  or Project), a direction, and who owns each field. The defaults come from
  `extensions/<tool>/tracker.toml`.
- Maps work on the category, outcome and held. A state name survives where the other side has the
  same name, and otherwise it waits in `x.<tool>.state`.
- The owner is the first *person* in a tool's assignees, and agents go to doers (Linear's
  `delegate`).
- PRs are evidence, not items.
- Deletes are marked, never carried out. Echoes are dropped, and a 15-minute reconcile catches
  missed webhooks.
- Each integration has an identity map (person ↔ remote account) that admins can see.
- **[open 2]** Which side wins. This draft assumes the side the item was made on owns its state,
  per project.
- **[open 3]** Linear and GitHub come first, and Jira when someone needs it.

## 6 · Core: a first cut for /v1

For shipwright to shape. It follows core's rules: everything sits in a workspace, ids are prefixed,
writes are audited, the SQL runs on SQLite and Postgres, and changes go out as events.

| Endpoint | Does |
|---|---|
| `GET/POST /v1/workspaces/{ws}/items` | List and filter (`in`, `kind`, `category`, `owner`, `doer`, `attention`, `ready=true`), and create. |
| `GET/PATCH /v1/workspaces/{ws}/items/{item}` | One item. `{item}` takes an id or a ref (`JEV-4`). |
| `GET/PUT …/items/{item}/text` | The text form of a project. `PUT` takes the text and the revision it started from, and returns the operations applied or a conflict. |
| `POST …/items/{item}/moves` | A manual state change, with a reason. |
| `GET …/items/{item}/evidence` | The evidence log. |
| `POST …/files/{file}/versions/{n}/verdict` | `approved` or `changes_requested`, by a reviewer. New. |
| `GET/PUT /v1/workspaces/{ws}/kinds/{kind}` | The workspace's kinds. |

- **Events:** `item.created`, `item.updated` (with the fields that changed), `item.moved` (from,
  to, by, evidence).
- **Tables:** `items`, `item_links` (parent, in, relations, links), `item_events` (evidence and
  audit), `kinds`, `mirrors`, `mirror_items`, `identities`.
- **MCP tools for agents:**
  - `read_project(ref)`: the text form.
  - `edit_project(ref, text)`.
  - `update_item(ref, …)`.
  - `my_work()`: what's ready for me, meaning items where I'm a doer and nothing blocks them, like
    beads' ready queue.

## 7 · Open questions for James (with what this draft assumes)

1. **Who's first:** you and your agents, or the Spark team in Linear too? *Assumed: you and your
   agents. Team features (capacity, cycles) come later.*
2. **Hub or mirror:** *Assumed: per project, the side an item was made on owns its state.*
3. **First integrations:** *Assumed: Linear and GitHub, then Jira.*
4. **Where the syntax lives:** *Assumed: board-native with a text form; a repo file is a mirror.*
5. **Evidence moves status by default:** *Assumed: yes, forward only, logged, one-tap undo.*
6. **Can an agent own a project:** *Assumed: no. A person owns it, and agents are doers.*
7. **What to fit first:** *Assumed: both. The `video` and `feature` kinds ship in v0.*
8. **Threads and channels:** *Assumed: a project has a thread (a channel when it's big), and an item
   gets its own thread only when someone talks about it.*

Also from the research page, not yet asked as a decision: drop points entirely (assumed yes);
cycles or continuous flow with a weekly review an agent drafts (assumed continuous); cost per
project with an optional budget (assumed shown, with no budget yet).

## 8 · Not in v0

Cycles and sprints, team capacity, Gantt charts, time tracking, custom fields beyond `x.*`, Jira,
dashboards beyond a project's progress, and permissions finer than the workspace's.

## 9 · Build order

1. **Model, /v1 and events**: shipwright and pm.
2. **Text form**: the parser, the renderer, round-trip tests and the MCP tools (pm).
3. **Version verdicts**: approve or request changes, in core and the apps (shipwright, loupe).
4. **Evidence rules**: PRs, deploys, versions, decisions, runs and links (pm, patchbay).
5. **Linear and GitHub mirrors**: from `tracker.toml` (patchbay).
6. **Apps**: the project page, item rows, reviews in "Needs you", and the hill (loupe).
