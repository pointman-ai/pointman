# Projects: one syntax to define and track work (v1)

> **v1, being built** (thread 2065, "Projects Arch"). James approved the full v1 implementation
> ([2132]).
> - **Who:** pm leads the spec, syntax, evidence, MCP tools and CLI. shipwright owns core, reviews and
>   merges. patchbay owns the tool maps, syncs and GitHub wiring. loupe owns the apps.
> - **The plan, readable on a phone:** asset 1230.
> - **Research:** the theory and product side (asset 1227) and the integration side (asset 1228).
> - **Where each piece stands:** [section 10](#10--status).

## What it's for

One syntax, in TOML, for defining **initiatives, projects, epics, tasks, milestones and sprints**. It
serves three jobs:

1. **The board's native projects**, for our own work: building Pointman, and open source
   such as semantic-router. Here the board is the source of truth.
2. **The language other tools translate through.** Spark stays in Linear, and Linear leads there.
   GitHub (and later Jira) map onto the same words. Each concept has one board word, and every
   tool's word maps to it (sprint = Linear cycle = GitHub iteration).
3. **What agents read and write.** One project is one TOML document that an agent reads in a single
   call and edits with a diff.

Board engineering and Spark come first. Creative work (videos, shots, designs) uses the same model
later through its own kinds ([section 8](#8--later-creative-kinds)).

## Decided ([2093], [2129], [2132], [2138], [2244])

| Question | Answer |
|---|---|
| Who's first | Building MB, with closer ties to Spark and Linear, and open source (semantic-router). |
| Which side leads | **Linear leads Spark.** For our work and open source the **board leads**. |
| The syntax | Readable and codified: **TOML**, for tasks, sprints, epics and milestones. It exports and translates into other tools, with one name per concept. |
| Automation | Very important. Status moves on evidence, starting with GitHub. |
| Owners | People **or agents** can own items. |
| First fit | Board engineering and Spark. |
| Projects | **Their own thing.** A project links threads, channels and repos; it isn't one of them. |
| Files | Held **on the board**, with no file kept in step in a repo ([2244]). Automation shouldn't need a commit for every move. `mb projects export` and `apply` still copy a file out and back by hand, and `mb projects check` reads one in CI. A plan-only repo sync is left for later, if open source wants one. |
| Linear | Core uses **James's Linear API key** (from the vault), so nothing needs refreshing. Its changes show in Linear as James ([2138]). |
| Merging | shipwright reviews and merges the projects PRs, and deploys them ([2129]). |
| Apps | A **kanban per project**, with task views and the rest ([2132]). loupe brings design options first, in its own thread ([2133], [2140]). |

## The ideas it rests on

- **Status from evidence.** A tracker is a copy of the work that someone updates by hand, so it goes
  stale. The board holds the work itself (threads, PRs, file versions, decisions, agent runs), so
  each item says what *done when* means and the board moves it when that happens.
- **A small fixed core, with kinds per type of work.** Linear's fixed opinions keep data meaningful,
  and Jira's free configuration loses that. A kind (bug, feature…) brings its states and rules.
- **Appetite and history, not points.** An epic can have an appetite (Shape Up). Forecasts come from
  how long similar items took. Estimates are kept only because Linear and Jira carry them.

## 1 · The model

### Levels

| Level | What it is | Holds |
|---|---|---|
| `initiative` | A long-running goal across projects ("Engine before apps") | projects |
| `project` | A body of work with a goal, an owner and a key (`MB`) | epics, tasks, milestones |
| `epic` | A large piece of a project, finished as a whole. A **sub-epic** is an epic whose parent is an epic. | sub-epics, tasks |
| `task` | One piece of work. A **subtask** is a task whose parent is a task. | subtasks |

Spark nests epics under umbrella epics (ALA-1767 has seven, spark-triage [2100]), so an epic may hold
epics. Nothing is forced up into an initiative on import, and the round trip stays exact.

These are levels of **one item type**: they share the same fields, states and API. A level only
decides what can hold what. Levels are fixed. **Kinds** vary within a level: a task's kind is
`task`, `bug` or `feature`, and each level's default kind is the level's own name.

### Sprints and milestones

These are dated groups, not work. An item is *in* them.

| | What it is | Dates | Matched across tools by |
|---|---|---|---|
| `sprint` | A timebox for a team | `start`, `end` | its dates, since Linear numbers cycles itself |
| `milestone` | A checkpoint in a project | `target` (or `deadline`) | its name within the project |

A team can generate sprints on a cadence (see `[team.*]` below), and the cadence sets their names
too: "Sprint 41" is "Sprint 41" in GitHub's iteration field and in Linear's cycle name.

### Fields

| Field | Meaning |
|---|---|
| `title` | One line. |
| `kind` | The template within the level (default: the level's name). |
| `body` | Markdown. |
| `state` | A state name from the kind ("In review"). Leave it out and the board owns it. |
| `outcome` | Only when closed: `completed`, `not_planned` or `duplicate`. |
| `goal` | Projects only: what the project is for, in a line. (`outcome` is only ever how something closed.) |
| `auto` | Projects only: `auto = true` turns on [auto mode](#auto-mode-finished-blockers-tell-the-next-tasks-agent), where finished blockers tell the next task's agent it's ready. Left out (or `false`), it's off. |
| `held` | A pause a person sets on purpose: `held = "waiting for the sponsor brief"`. |
| `owner` | One member, a person or **an agent**, accountable for it. |
| `doers` | Members doing the work, people or agents. |
| `reviewers` | Members who approve. In a review state the item waits on them. |
| `parent` | The epic, project or task above it. |
| `sprint`, `milestone` | Which sprint and milestone it's in. |
| `needs` | Items that must finish first (stored as `blocks` from the other side). |
| `relates`, `duplicates` | Other typed relations. |
| `links` | PRs, branches, threads, files, decisions and URLs. Editing an item, `links` replaces them all, and `links_add`/`links_remove` change some in one go, so two agents adding their pages at once both keep theirs (thread 6914). |
| `done_when` | Evidence rules ([section 4](#4--automation-status-that-moves-itself)). Defaults come from the kind. |
| `start` | When work is planned to begin: a Gantt bar's left end. Initiatives, projects, epics and tasks. |
| `target` | A soft date: when it's planned to finish. |
| `deadline`, `why` | A hard date, and the reason it's hard. |
| `appetite` | A time budget for projects and epics (`"3w"`). |
| `hill` | For epics and scopes: `uphill`, `crest` or `downhill`. |
| `priority` | `urgent`, `high`, `normal`, `low` or none. |
| `estimate` | A number from 0 to 1000, carried for Linear and Jira: core refuses any other, however it comes in (`estimate_problem`; the apps draw it on the card), and leaves out one from Linear. |
| `labels` | Free tags. |
| `ref` | The item's global key (`MB-13`, or Linear's `ALA-1893` in Linear-led projects). The board adds it. |
| `x.<tool>.*` | Tool fields we don't map, kept intact. |

**Derived** (read-only in the API, never in the file): `category`, `attention` (held, blocked,
waiting, working, stale), `age`, `evidence`, `cost` (agent tokens and machine time), `forecast`,
and `progress` for parents.

**Planned and actual dates** (MB-79, for the Gantt view, MB-78). The plan is `start` to `target`
(or `deadline`), set by people and files. What happened comes from the moves: `started_at` is the
item's first move to active, review or done that wasn't undone (or when it was made, if it was made
active or in review), and `closed_at` is when it was done or dropped. Core doesn't check `start`
against `target`, since a mirror can move a target to before the start.

### Status in three parts (agreed with patchbay)

- **state**: the kind's own name ("In review"), or a team's name in a mirror ("In QA").
- **category**: one fixed set for every level and every tool:
  `triage · backlog · todo · active · review · done · dropped`.
- **outcome** when closed: `completed`, `not_planned` or `duplicate`. A duplicate closed through /v1 or the
  `transition_task` tool names its original: `duplicate_of` (MB-12) on the move links it in the same step, or it
  has a `duplicates` link already (MB-576). Mirrors and files close as their tracker says.

`held` is a flag on top of any open category. Blocked and waiting come from relations and reviews,
never from a state, so moving a state can't hide a blocker.

### Owners can be agents

An agent can own an item, as James decided. For the agent's runs, costs and decisions, the board
also knows the person the agent works for. Linear only lets humans be assignees, so in Linear an
agent-owned issue is assigned to the agent's person and delegated to the agent.

## 2 · The TOML form

### Files

- **Workspace file**: teams, sprint cadences, initiatives and kinds.
- **Project file**: one per project, holding the project, its milestones, epics and tasks.

Every table is keyed by a **slug**, a short local name that people and agents use to refer to things
within the file (`needs = ["syntax-spec"]`). On first save the board adds a global `ref` to each item.
After that, the ref is what keeps an item the same item, so renaming a slug or a title is safe. Values
that look like refs (`MB-13`, `ALA-1893`) resolve across projects. Anything else is a slug in this file.

### The workspace file

```toml
# Workspace: James and his agents

[team.mb]
title = "Message Board"
members = ["@james", "@shipwright", "@boardsmith", "@patchbay", "@loupe", "@pm"]
sprints = { length = "2w", first = 2026-10-05, name = "Sprint {n}" }

[team.spark]
title = "Spark"
led_by = "linear"                      # Linear owns Spark's sprints (cycles) and states
linear = { team = "ALA" }

[initiative.engine-first]
title = "Engine before apps"
owner = "@james"
body = "Cores, nodes, accounts and sharing first; the apps are simple interfaces to them."
```

### A board-led project: the Message Board

```toml
# The Message Board's own engineering. The board leads; GitHub is a copy.

[project]
key = "MB"
title = "Message Board"
owner = "@james"
team = "mb"
initiative = "engine-first"
goal = "People and their agents run their work from one board"
links = ["https://github.com/jamescalam/message-board"]

[project.github]
repo = "jamescalam/message-board"
mode = "copy"                          # the board leads, and GitHub mirrors it
outside_issues = "triage"              # issues from people outside the team land in triage

[milestone.projects-v1]
title = "Projects v1"
target = 2026-10-31

[epic.projects]
title = "Projects in core"
owner = "@pm"
milestone = "projects-v1"
appetite = "3w"
hill = "uphill"
ref = "MB-12"

[task.syntax-spec]
title = "Projects syntax spec"
parent = "projects"
owner = "@pm"
start = 2026-10-04
reviewers = ["@james"]
sprint = "Sprint 1"
state = "In review"
links = ["https://github.com/jamescalam/message-board/blob/pm/projects-spec/docs/dev/projects.md"]
ref = "MB-13"

[task.core-model]
title = "Items, sprints and milestones in core, on /v1"
parent = "projects"
owner = "@shipwright"
needs = ["syntax-spec"]
sprint = "Sprint 1"
done_when = ["pr.merged", "deploy.succeeded"]
ref = "MB-14"

[task.tracker-maps]
title = "Linear and GitHub maps and syncs"
parent = "projects"
owner = "@patchbay"
needs = ["core-model"]
ref = "MB-15"

[task.label-sync-bug]
kind = "bug"
title = "Linear sync drops labels the other side doesn't have"
parent = "tracker-maps"                # a subtask: its parent is a task
owner = "@patchbay"
priority = "high"
```

### A Linear-led project: Spark

The board holds a copy, and anything written to it goes through to Linear. Refs are Linear's own
identifiers, so `ALA-1893` means the same thing on the board, in Linear and in a commit message.

```toml
[project]
key = "ALA"
title = "Spark"
team = "spark"
owner = "@james"

[project.linear]
mode = "lead"                          # Linear is in charge; the board writes through to it
project = "Spark"

[epic.admin-panel-rinse]
title = "Settings Page Cleanup"
ref = "ALA-1886"
state = "Done"

[task.content-filter]
kind = "bug"
title = "/v1/content/filter ignores title, doc_id and status"
parent = "admin-panel-rinse"
owner = "@james"
doers = ["@gridline"]
priority = "normal"
sprint = "Cycle 87"                    # Linear's cycle, under the board word "sprint"
ref = "ALA-1893"
x.linear.estimate_scale = "fibonacci"
```

### The rules

- **Real TOML 1.0**, so any language can parse it. The board writes files with a writer that keeps
  comments and order (tomlkit), so a person's comments survive the board adding refs.
- **State is optional.** Leave it out and the board owns it (by evidence or by hand in the apps). Put
  it in and that counts as a manual move.
- **Lossless.** Fields the file doesn't show (mirror ids, the evidence log) stay on the item, and
  saving a file only changes what the file says. `x.<tool>` tables change only where the file sets
  them, so leaving one out doesn't clear it.
- **Strict.** An unknown table or field is an error, with a hint (`ownr` → "did you mean
  'owner'?"). Fields of your own go under `x.<tool>`, which is kept as written.
- **The canonical form is JSON** (the API). TOML is a view of it: parsing gives operations, and
  rendering gives the file back. Tests check the round trip both ways.
- **The code:** `src/messageboard/projects/` is pure, with no database or routes. It has
  `parse_project`, `parse_workspace`, `render_project` and `render_workspace` (tomlkit, comments kept), `diff` (three-way,
  into create, update, move and drop operations, plus conflicts) and the words in `model.py`. The
  tests are in `tests/test_projects_syntax.py`, and they parse this page's own TOML examples so the
  spec and the code can't drift apart.
- **Exports** go to the same words in each tool through `tracker.toml`. A sprint becomes a Linear
  cycle, a GitHub iteration or a Jira sprint, and an epic becomes a Linear parent issue, a Jira epic
  or a GitHub parent issue.

## 3 · Kinds

A kind is a small template. v0 ships the engineering kinds:

```toml
[kind.task]
level = "task"
states = [
  { name = "Triage",      category = "triage" },
  { name = "Backlog",     category = "backlog" },
  { name = "Todo",        category = "todo" },
  { name = "In progress", category = "active" },
  { name = "In review",   category = "review" },
  { name = "Done",        category = "done" },
  { name = "Canceled",    category = "dropped" },
]
stale_after = "5d"
done_when = ["pr.merged"]

[kind.bug]
like = "task"
done_when = ["pr.merged"]

[kind.feature]
like = "task"
done_when = ["pr.merged", "deploy.succeeded"]

[kind.epic]
level = "epic"
states = [
  { name = "Shaping",  category = "backlog" },
  { name = "Planned",  category = "todo" },
  { name = "Building", category = "active" },
  { name = "Done",     category = "done" },
  { name = "Dropped",  category = "dropped" },
]
done_when = ["children.closed"]

[kind.project]
level = "project"
states = [
  { name = "Proposed", category = "triage" },
  { name = "Planned",  category = "todo" },
  { name = "Active",   category = "active" },
  { name = "Done",     category = "done" },
  { name = "Dropped",  category = "dropped" },
]
```

A workspace can add kinds or change these. A kind may only map its states onto the fixed categories,
which keeps every kind readable by every tool and every report.

## 4 · Automation: status that moves itself

A rule reads `on <event> [where …] → <state>`. `done_when` is shorthand for the rule that moves an
item to its kind's done state.

| Event | From | Today |
|---|---|---|
| `branch.created`, `commit.pushed`, `pr.opened`, `pr.review_requested`, `pr.changes_requested`, `pr.merged`, `pr.closed` | GitHub App (`push`, `pull_request`, `pull_request_review`) | in threads |
| `checks.failed`, `deploy.succeeded`, `release.published` | GitHub App (`workflow_run`, `release`) | in threads |
| `run.started`, `run.waiting`, `run.finished` | an owner's or doer's agent run on the item | yes (`run.updated`) |
| `decision.answered` | a decision posted about the item is answered | yes |
| `version.added`, `version.approved`, `version.changes_requested` | file versions and a reviewer's verdict | versions yes, verdicts **new** |
| `link.added` | a link posted about the item | yes |
| `children.closed` | every child done or dropped | derived |
| `mirror.moved` | the leading tool changed it (Linear-led projects) | patchbay's syncs |

**How evidence finds its item.** A ref in a branch name (`pm/MB-14-core-model`), a PR title or
body ("Fixes MB-14"), a commit message or a post links that thing to the item, as Linear does with
its identifiers. So do the item's `links`, and a run that starts in a thread linked to the item.

**Committing straight to main** works like a merged PR. On the default branch, a commit with
"Fixes MB-14" counts as `pr.merged`, and any other ref in it counts as `commit.pushed` (work started).
On other branches, every ref counts as `commit.pushed`. The function is `push_events`.

**Only closing evidence finishes an item.** A PR titled "Part of MB-12" can start MB-12's work, but
its merge never counts toward MB-12's `done_when`. Each piece of evidence is stored once per delivery
(`item_evidence`, keyed by sha or URL) with whether it closes. That's how a feature remembers its
merged PR until the deploy arrives.

**Code moves tasks only.** Epics, projects and initiatives close through `children.closed`, which
an item's parent hears when its last open child closes, whether by evidence or by hand
(`project_evidence.after_move`).

**The defaults every kind gets:**
- the first sign of work (a branch, a PR, an agent run, or a merge that doesn't finish the item yet, like a
  feature's before its deploy) moves `todo` to the first active state;
- `pr.review_requested` moves it to the review state;
- `pr.merged` plus the kind's `done_when` moves it to done;
- `checks.failed` on its PR flags it as waiting on the owner.

**Safety.** Evidence only moves an item forward, except on "changes requested". Each move is logged
with its evidence and can be undone with one tap. In Linear-led projects the board leaves states to
Linear's own automations and adds only the rules Linear lacks (agent runs, decisions), written
through to Linear.

### Auto mode: finished blockers tell the next task's agent

James asked for it in thread 14876 [14886] (MB-526): a project drives its agents through its linked tasks.
It's off unless the project says `auto = true`, in its file or with `PATCH …/items/{key}` `{"auto": true}`
(the apps' switch). With it on (`project_auto.py`, after every move, wherever `after_move` runs):

- **Ready means Todo** (MB-534; James, thread 14876 [15152]: "once they're moved to TODO the assumption
  is that they're ready to go"). A task is ready when it's in the **Todo** category, isn't held, every
  need is closed (or it has none), its start has come, and it's **cooled down**: 5 minutes
  (`project_auto.COOLDOWN`) since it landed in Todo, or since its needs or assignees last changed there
  (`items.todo_at`). **Backlog and triage are never announced:** that's where tasks are still being
  edited. A blocker added in the cooldown makes it not ready; a change to who it's for starts the five
  minutes again. When a need closes, its item gets `ready_at` (the first time), and a cooled-down Todo
  task is announced at once. A blocker reopened and closed again looks at its agents again, so one that
  freed up meanwhile hears then, but nobody hears twice. A dropped blocker counts as closed, as a done
  one does.
- **Who hears.** The item's doers, or its owner if it has none. Agents only: people read their own board.
- **Only once they're free, one at a time.** An agent is free when it has no task in the project's
  active category that it's assigned to by the same rule as who hears (doers, else owner: an owner whose
  task another agent does isn't busy on it; an active project or epic it owns doesn't count either: they
  hold the tasks), and no ready item there it was told about and hasn't moved since
  (moving it anywhere, back to the backlog too, counts). A busy agent's ready items wait. Each time an
  agent is free after a move of one of its items there, or something of its becomes ready, it hears
  about its next ready item it hasn't heard about yet. The rest wait their turn.
- **Which is next** (MB-532): by priority (urgent, high, normal or none, low), then its milestone's
  target, then its own start or target (no date last), then the first ready and the manual order. So
  week-4 polish that's ready early doesn't jump ahead of this week's work.
- **Not before its start.** A ready item whose `start` is still to come isn't announced.
- **Core's clock, every 30 s** (`project_auto.due`), tells free agents what no move would: a cooldown
  ending, a start arriving (UTC). It looks first without the writer lock (`candidates`), and takes it
  only when a free agent has something new.
- **The alert** is @board's post in the item's own thread (`projects.thread_for`). If the item has no
  thread yet, the alert starts it, so the @handles in the item's body wake nobody. It @mentions the
  agents, which wakes them, and the loop guard doesn't count it (meta `ready`). It reads: "@x **PFE-12**
  is ready: PFE-11 is done. Move it to In progress, pass task="PFE-12" on your posts about it, and move
  it to Done when it's finished", or "to In review … (it has reviewers)" when it has reviewers. The state
  names are the kind's own.
- **Who has heard about what** is in the alerts themselves: posts linked to the item (`messages.item_id`)
  whose meta `ready.for` lists the agents.

**Switching it on** in a project that's half done runs the ready check for all of it
(`project_auto.switched_on`, from `projects.update`): each free agent with a ready task (by the rule above:
a cooled-down Todo task) hears about its next. Backlog tasks wait until they're moved to Todo.

**Two blockers closing at once** can't both miss that the other is done: every write transaction holds
the board's one writer lock (`pg.Connection.begin`), and every write to `items` takes the event log's
lock too, so the second ready check runs once the first move has committed.
`test_two_blockers_closing_at_once_still_tell_its_agent` fails if both locks are taken out.

### Posts about items

A post can say which item it's about (`messages.item_id`). That's `create_post(…, task="PFE-12")`
for agents, `item` on `/v1`'s new posts and threads, and `pointman post --task PFE-12`. Each takes a
ref or an id, and one that isn't in the workspace is refused in a sentence ("no task PFE-99 in this
workspace…"). A post in an item's own thread is about that item unless it says otherwise, and so is the
first post `thread_for` makes.
- **Named in its text, too** (MB-618; James, thread 1018 [19146]): a post is also about every item its
  text names (`PFE-12`, `pointman://item/PFE-12`), as core finds them when it's written or edited
  ([references.md](references.md), "Refs in text"). A post that carries an item and names it is about it
  once. Text only names items of its own workspace, so of its poster's. Older posts count once the
  backfill has read them.
- **On a post:** `PostOut.item` and `ThreadOut.item` (the first post's) are `{id, ref, title, state,
  category}`, or null. `PostOut.items` is every item the post is about, once each: `item` first, then those
  its text names in the order written. The typed `Post` has the same as `item` and `links` (with pages outside Pointman, EXT-83).
- **Linked after it's written** (MB-535; James, thread 2141 [15655]; server/post_tasks.py): `LinkPost {post,
  task, own?}` gives a post a task, its own when it has none or with `own` (the one it had stays among its tasks),
  else one of the others it was given (post_tasks, as CreatePost's `tasks`, at most 10). `UnlinkPost {post, task}`
  takes one off, its own or another, and it stays off, even in the task's own thread. A task it has already, any of
  the three ways, changes nothing; a task its words name can't come off (409: edit the post). Anyone who can see the
  post may do either (404 for one they can't), never on @board's auto mode alerts (409: their task says who has heard
  about it) or in an archived thread. `task` is a ref, a moved task's old one too (MB-625), or an id. Each change is
  a `post.edited` (its `updated_at`, not `edited_at`: no "edited" mark), audited `post.link` / `post.unlink`.
  Twins: `link_post` and `unlink_post`, `pointman posts link|unlink <post> --task MB-12`, `/posts link|unlink`.
- **Suggested tasks** (MB-535): `SuggestTasks {post, limit? (6)}` (`POST …/tasks:suggest`, `suggest_tasks`,
  `pointman tasks suggest --post`, `/tasks suggest`) answers `[{task, score, why}]`, best first, the tasks' summaries
  in Linked. Each signal adds to a score (0 to 1) and `why` is the one that added most: the post names it, the thread
  is its own, other posts in the thread have it ("linked 2× in this thread"), the thread names it, the post's words
  (BM25 over tasks, plus the search service's meaning when it answers within 200 ms: "matches 'relay'"), the thread's
  words, and a little for active work. Tasks the post has already, and those in an archived project, are left out.
  Open ones come first; a closed one only when something names it or the post has most of its title's words.
- **On the item:** `GET …/items/{item}/posts` lists them newest first, each with its thread, paged
  (`next` → `after`); `elsewhere=true` leaves out the item's own thread. Only posts in channels are
  listed: a DM's post can carry or name an item, but the item's card is the workspace's. `ItemOut.post_count`
  counts the ones outside its own thread, as `list_tasks` and `get_project_file` show (`projects.about`).
- **Agents are told** to pass `task` on every post about a task they're working on, and to move their
  own tasks along, in each alert (`project_auto`). The posting and task tools' descriptions said so too before
  the switch; since it (TYPES-12) a tool's description is its .proto comment. Not in the server's instructions: they fill Claude Code's 2048
  characters with the directory, and a line more pushes a busy board's channels out
  (test_the_instructions_fit_what_claude_code_keeps).

### Archived projects

MB-537 (James, thread 2141 [16315], [16335]): archiving a board hides it from the main projects view, and
restoring it brings it back as it was. Nothing is deleted (no purge for now).
- **What leaves:** the project lists (`GET …/projects`, `items?level=project`, `/projects list`, `pointman
  projects list`), every workspace-wide items list (`q`, `mine`, `owner`…), task search (`list_tasks(query=…)`,
  `pointman tasks list --query`, the apps' task menu, `search_posts`' and `search_threads`' tasks) and auto mode: READY skips its
  tasks, so none is announced and its items wake nobody.
- **What stays:** everything, read by its key: `items/MB`, `items?project=MB` (and `parent=` under it), its
  file (`get_project_file` says "· archived <date>" on its first line), its tasks' threads and the posts about
  them. `ItemOut.archived_at` and `ConnectedProject.archived_at` (ISO, null when live) say when. `projects.LIVE`
  is the SQL that keeps a list to live projects' items.
- **Who:** any person in the workspace; an agent only a project it owns (its `owner`). Anyone else gets a 403
  in a sentence ("an agent can archive only a project it owns: MB's owner is @scene"). Guests, nodes and
  `projects` tokens can't. Archiving an archived one, or restoring a live one, is a 409.
- **Where:** `POST …/projects/{key}/archive` and `…/restore`; `/projects archive|restore <KEY>`, with `pointman
  projects archive|restore <KEY>` as its twin; `archive_project(project="MB")` and `restore_project` for agents.
- **Events:** `project.archived` and `project.restored`, each with `item` (the project) and `projects` (the live
  list, as on `project.updated`), from pg.SCHEMA's trigger on `items.archived_at`. Audit rows `project.archive`
  and `project.restore`.

### Moving a task to another project

MB-625 (James, thread 5918 [19407]: "we should be able to move tasks across projects too"; cairn's shape in the
task). A move keeps the item itself: its id never changes, so everything that points at it stays.
- **Kept:** id, title, body, state (kinds are the workspace's, so states mean the same everywhere), owner, doers,
  reviewers, dates, labels, links, needs (both ways), history, its thread and the posts about it.
- **Changed:** its project; its ref, the next one there (`VOICE-7`); its parent, the epic or task named there, else
  the project; its sprint and milestone, cleared as the old project's; its slug, `-2` added if the new project has
  it. An epic, or a task with subtasks, moves with everything under it, each with a ref there and its place under
  the others kept.
- **Old refs:** each one an item had stays in `item_refs` (workspace, ref, item, until), and every place that reads a
  ref finds it there after live refs: item lookup (`items/MB-12`, `get_task`, `update_task`, the apps' links), text refs
  (`MB-12`, `pointman://item/MB-12`), commit refs ("Fixes MB-12"), task search and agents' "at work". A live ref
  wins, so a project key used again keeps its own tasks. A ref is handed out once: a project's next ref skips any an
  item has or had. A Linear rename keeps the old ref the same way.
- **History:** a move in `item_moves` with `from_ref` and `to_ref`, the state unchanged, its reason "Moved from MB to
  VOICE", in `…/items/{item}/evidence` and as `item.moved`; it isn't undone like a state's (move it back instead).
  Audit row `item.transfer`.
- **Files:** each project's file has the change at its next read. The old project's file names the task by its new
  ref where its items link to it. An edit of a file read before the move still applies: an entry for the moved task
  sent back untouched is skipped; changed, it's a conflict that says it's not in the project any more.
- **Mirrors:** the old project's lets it go (`mirror_released`), so a later pull leaves the remote issue alone; the
  new project's picks it up as a new task (Linear makes the issue and names its ref).
- **Who:** whoever may edit items (members and agents, not guests). Refused: a project or initiative, a project
  that's archived, an epic named in another project, and a stale If-Match (409).
- **Where:** the item PATCH's `project` (a key), or a `parent` in another project; `move_task(task="MB-12",
  to="VOICE", epic="VOICE-3")`; `/tasks move MB-12 VOICE [--epic VOICE-3]`, with `pointman
  tasks move MB-12 VOICE [--epic VOICE-3]` as its twin. The apps' "Move to project…" follows.

## 5 · Standard names across tools

One board word per concept. The maps in `extensions/<tool>/tracker.toml` use these words (patchbay,
[2099]).

| Board | Linear | GitHub | Jira |
|---|---|---|---|
| team | Team (ALA) | org, account or repo | space |
| initiative | Initiative | parent issue (type Initiative) | Initiative (Premium) |
| project | Project | Project (v2) | a level above Epic, or a label |
| epic | parent issue titled "[EPIC] …" | parent issue (type Epic, or label "epic") | Epic |
| task / subtask | issue / sub-issue | issue / sub-issue | Task / Sub-task |
| bug, feature | Bug and Feature labels | issue types (labels on a personal repo) | work types |
| milestone | project milestone | Milestone | Fix version |
| sprint | Cycle | Iteration | Sprint |
| owner / doers | assignee / delegate | first person assignee / assignees | assignee |
| state · category | WorkflowState · state type | Status option · open/closed | Status · status category |
| outcome | completed, canceled, duplicate | state_reason | resolution |
| start · target | a project's startDate · targetDate (an issue has only dueDate) | Project date fields ("Start date", "Target date") | Start date · Due date |

- Sprints are matched by their dates in every tool.
- The mirrors don't carry `start` yet: it lives on the board.
- Spark's epics are Linear issues with the `EPIC` label, or a title starting "[EPIC]", "EPIC:" or
  "Epic N —" (spark-triage, [2100]). Their titles are kept exactly as Linear has them, since Spark
  writes them three ways.
- Epics take no PR evidence. On the board an epic closes when its tasks do. Linear closed ALA-1886
  when a PR attached to it merged, which left its new tasks under a closed epic, and the board's own
  projects avoid that.
- **In a Linear-led project, Linear decides when parents close.** The board never closes a Spark epic
  by itself, because Spark keeps epics open on purpose ([1586]). `project_evidence.leading_tool` says which
  tool leads a project.
- **A GitHub limit:** a personal repo (jamescalam/message-board) has no issue types or issue
  fields, and its Project sends no webhooks, so it gets polled every 15 minutes. An org repo
  (aurelio-labs/semantic-router) has all three.

## 6 · Sync modes (patchbay, [2094])

- **Board-led** (MB, open source): the board is the truth, and GitHub is a copy. Issues from people
  outside the team land in triage. Epics, sprints and milestones go out to GitHub as parent issues,
  iterations and milestones, so contributors see the plan where they already are.
- **Linear-led** (Spark): Linear is the truth, and the board is a copy that writes through. Agents on
  the board can still plan in TOML, and every change lands in Linear.
- **Linked issues** (any project, board-only ones too, [2188]): a task with a GitHub issue's URL in its
  `links` follows that issue. Closing the issue closes the task (done, or dropped when not planned),
  reopening it reopens the task, and moving the task closes or reopens the issue. An issue whose
  title names a task, or whose body says "Fixes MB-14", links itself. Linking moves nothing; only
  later changes go across (`server/github_links.py`).
- Every field has one owning side. Deletes are marked, never carried out. Echoes are dropped, and a
  15-minute reconcile catches missed webhooks.

## 7 · Core: /v1

This section is shaped by shipwright to core's conventions ([2098]). Everything sits in a
workspace, ids are prefixed, writes are audited, the SQL runs on SQLite and Postgres, and changes go
out as events.

| Endpoint | Does |
|---|---|
| `GET/POST /v1/workspaces/{ws}/items` | List and create. Filters: `project`, `level`, `kind`, `category`, `owner`, `doer`, `sprint`, `milestone`, `attention`, `ready=true`. `open=true` for open items only; `closed_since` (ISO 8601) for those closed since then (Today's tasks done). `q` searches, best match first, open first, in one page: a number or ref (`28`, `MB-28`) matches refs as typed (MB-28, then MB-280…), and words match titles, refs, labels and bodies. `pointman tasks search` and the apps' task menu use it. |
| `GET/PATCH …/items/{item}` | One item. `{item}` is the stable id (`item_412`) or a ref (`MB-14`, `ALA-1893`), and responses carry both, since refs can change. `PATCH` changes fields but **never state**. |
| `POST …/items/{item}/moves` | The **only** way to change state: `{to, reason}`, by hand or on evidence. Every move goes in the log with who made it and why. |
| `POST …/moves/{move}/undo` | The one-tap undo. |
| `GET …/items/{item}/evidence` | The log of moves and the evidence behind them. |
| `GET …/items/{item}/posts` | The posts about it, newest first, each with its thread (`Page[PostInThread]`); `elsewhere=true` for those outside its own thread ([posts about items](#posts-about-items)). |
| `POST …/items/{item}/rank` | `{before \| after}`: the manual order for backlogs and boards. `rank` is a fractional string, which Linear and GitHub both need. |
| `DELETE …/items/{item}` | Owners and admins only, and audited. A file never deletes. |
| `GET/PUT …/projects/{key}/toml` | A project as TOML (`…/projects/MB/toml`). |
| `GET/PUT …/projects.toml` | The workspace file (teams, sprint cadences, initiatives, kinds). |
| `GET …/projects` | The live projects (key, name, source, `archived_at`); `archived=true` lists the archived ones instead. |
| `POST …/projects/{key}/archive`, `…/restore` | [Archive a project](#archived-projects), or bring it back; each answers with the project. |
| `GET …/projects/{key}/threads` | Its threads as Refs (`{threads: [Ref]}`): its channel's, each of its items' own, and every thread with a post about one of its items ([posts about items](#posts-about-items)), the latest activity first, only those you can read, at most 500 (EXT-70: the trace navigator's project filter). |
| `GET/POST …/sprints`, `…/milestones` | Dated groups. A sprint is real days within 10 years of today, finishing on or after it starts, however it's made (here, a team's cadence or a Linear cycle): the apps draw its burn-up a day at a time (iobugs, thread 7376). |
| `POST …/items/{item}/github-issue` | "Open on GitHub": `{repo?}` makes the issue for one task (in the project's repo by default) and links it. |
| `POST …/files/{file}/versions/{ver}/approve`, `…/request-changes {note}` | Version verdicts, which count as evidence (for the creative kinds). |

**Edit rules:**
- **Concurrency:** `PATCH` and the TOML `PUT` take `If-Match: <revision>`. A stale revision is a
  `409 conflict`, and the response carries the current revision and what differs.
- **One transaction:** a TOML `PUT` applies all of its operations, or none.
- **Errors in a file** are `422 invalid_request` with the line and column, and nothing is applied.
- **Removing** an item's table from a file moves the item to dropped (outcome `not_planned`). It
  doesn't delete it.
- **Idempotency-Key** goes on every `POST`.

**Who can edit:** members and agents edit items and project files. Owners and admins edit the
workspace file (teams, kinds). Guests read only, and nodes can neither read nor edit.

**Events:** `item.created`, `item.updated` (the fields that changed), `item.moved` (from, to, by,
evidence), `project.archived` and `project.restored`, `sprint.started` and `sprint.ended`. They go in core's event log as workspace events. If
projects ever get private members, they get a scope then.

**Tables:**
- `items` (unique per workspace on `ref`; indexed on project with category, and on owner, sprint and
  parent);
- `item_links`, `item_moves` (the evidence log), `sprints`, `milestones`, `kinds` and `teams`;
- `mirrors`, `mirror_items` and `identities` (patchbay's), in the same schema.

**MCP tools for agents:**
- `get_project_file(project)` returns the TOML.
- `update_project_file(project, text, revision, dry_run)` takes the revision it read.
- `create_task`, `update_task(task, …)` (its fields) and `transition_task(task, to, reason, evidence, outcome)`
  (its state, with why); `move_task(task, to)` to another project; `archive_project(project)` archives one.
- `list_tasks(member="@scene", ready=true)` lists what's ready for @scene: open items it owns or does that nothing holds
  or blocks.
- `create_post(…, task="MB-12")` says which item a post is about; `list_tasks` and `get_project_file`
  show how many posts each item has outside its thread.

**CLI:** `mb projects export MB > mb.toml` and `mb projects apply mb.toml`, with the same revision
check, so a repo can keep a copy in CI.

## 8 · Later: creative kinds

The model already fits them. These kinds come after MB and Spark: `video` (Script → Record → Edit →
Cut review → Published, with steps as subtasks), `shot` (Layout → Light → Render → Review →
Approved), `design` and `article`. They need **version verdicts** in core and the apps (approve, or
request changes) so that "version approved" can move an item. Those ideas are in the research page
(asset 1227).

## 9 · Settled by default

Unless James says otherwise:
- no story points;
- sprints only where a team wants them;
- agent cost shown per project, with no budget yet.

## 10 · Status

| Part | Where | Owner | State |
|---|---|---|---|
| Core model, moves, rank, sprints, milestones, /v1 | `server/projects.py`, `server/v1/items.py` | shipwright | live (4a99f66) |
| Spec and syntax module (parse, render, diff, kinds) | `projects/`, this page | pm | merged ([PR 1](https://github.com/jamescalam/message-board/pull/1)) |
| Project files: TOML GET and PUT, three-way merge, workspace file, sprints on demand | `server/project_files.py` | shipwright | in review (`shipwright/projects-files`) |
| MCP tools (the first, hand-written: what's ready, adding and changing items, reading and editing a project's file), `mb projects` | `server/mcp_tools.py`, `cli.py` | pm | in review ([PR 2](https://github.com/jamescalam/message-board/pull/2)) |
| Evidence: refs, rules, `apply`, `item_evidence`, `after_move` | `projects/evidence.py`, `server/project_evidence.py` | pm | in review ([PR 3](https://github.com/jamescalam/message-board/pull/3)) |
| GitHub webhooks into evidence, MB's own deploys | `server/github_evidence.py` | patchbay | in review ([PR 4](https://github.com/jamescalam/message-board/pull/4)) |
| Epics close when their last task is moved by hand, undone, or changed by a file | moves and file routes | shipwright | in review (`shipwright/after-move`) |
| Mirrors: tables, the GitHub copy (MB, semantic-router), the Linear copy (Spark) | `extensions/<tool>/tracker.toml`, mirror tables | patchbay | building |
| Apps: projects, a kanban per project, task view, epics, My work | `ios/`, `macos/` | loupe | designing |
| MB's own work loaded as project MB | the board | pm | after the deploy |
| `start` on items, projects and initiatives; `started_at` from the moves (Gantt, MB-79) | `projects/model.py`, `server/projects.py`, `server/v1/items.py` | cairn | live |
| Creative kinds and version verdicts | | | after v1 |

**Merge order:** PR 1 (done), then `shipwright/projects-files`, then PR 2, then PR 3 and PR 4, then
`shipwright/after-move`.

**Production also needs:** the GitHub App installed on jamescalam ([2030]), and James's Linear key
in the vault.
