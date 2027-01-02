# Today: sections of blocks, and your todos

James, thread 7945 ([7946], [7950], [7953]): todos you write in Today, kept so you can look back at past days and
so what isn't done carries over; Today built from sections you choose and order; extensions adding sections of
their own; and everything on it drawn with the blocks the blocks pane draws (panes.md, "Blocks, version 2").

This is the contract the three parts build to: core (todos, Today's sections, inputs), the apps (drawing it,
history) and extensions (sections of their own). A change to it is made here first.

## Todos

Yours, in core, the same on every device.

| Field | Type | |
|---|---|---|
| `id` | `todo_<n>` | |
| `text` | 1–500 characters, one line | |
| `link` | optional URL: `messageboard://…` (a thread, post or task) or `https://…` | What it's about |
| `position` | number | Order in the list, lowest first. A move sets it between its new neighbours |
| `created_at` | time | |
| `done_at` | time or null | When it was ticked. Unticking sets it back to null |

Deleting removes it (not shown in history). No other states: a todo is open or done.

**Days are yours:** every read that's about a day takes `tz`, an IANA zone (`Europe/London`), and core works out
that day's midnight in it. A bad zone is a 422.

- **Today's todos:** every open todo, whatever day it was made (so yesterday's unfinished ones are simply still
  there: nothing is copied), and those done today, in `position` order with the done ones after the open.
- **A past day** (history): the todos done that day, and those that were open at its end (made by then, not done
  by then, not deleted).

### REST (`/v1/me/todos`)

- `GET /v1/me/todos?day=YYYY-MM-DD&tz=…` → `{day, open: [Todo], done: [Todo]}` for that day as above. Without
  `day`, today.
- `GET /v1/me/todos/days?tz=…&before=YYYY-MM-DD&limit=30` → `[{day, done, open}]` counts per day, newest first,
  for the history's day picker (days with none left out).
- `POST /v1/me/todos` `{text, link?, after?}` → the todo. At the end of the open ones, or after `after`.
- `PATCH /v1/me/todos/{id}` `{text?, link?, done?, before? | after?}` → the todo.
- `DELETE /v1/me/todos/{id}` → 204.

Each change sends the event `today.updated` `{sections: ["todos"]}` to your apps (events.read, as other events).

## Today

`GET /v1/workspaces/{ws}/today?tz=…` → Today as sections, in your order:

```json
{"day": "2026-10-12", "version": 31,
 "sections": [
   {"id": "rings", "title": null, "blocks": [ … ]},
   {"id": "needs_you", "title": "Waiting on you", "blocks": [ … ]},
   {"id": "todos", "title": "Todos", "blocks": [ … ]},
   {"id": "done", "title": "Done today", "blocks": [ … ]},
   {"id": "ext:github/reviews", "title": "Reviews", "pane": {"extension": "github", "pane": "reviews", "target": {}}}
 ]}
```

- **Core's own sections** come with their `blocks`, built by core from what it has (blocks as panes.md has them,
  plus the additions below).
- **An extension's section** comes with `pane` instead: the app opens it as it opens a blocks pane (PaneHub, the
  node draws it) and puts it in Today. Its title is the extension's.
- **`version`** moves with any change to what Today shows. `today.updated` `{sections, version}` names the
  sections that changed, and the app reads just those again: `GET …/today?tz=…&sections=rings,todos`. Core sends it
  for todos, for what needs you, for what's done, and for runs and machines too (the rings move with them).
- **In the launch:** `GET …/launch` includes `today` as above (it takes `tz` too), so the first screen is still
  one request.

### Core's sections

As todayapps draws them ([7970]), each exactly as Today shows it now:

```
rings: stack (h), id "rings", four ring:
  {id: "ring.needs_you", value: n, fill: min(1, n/3), tone: "bad", title: "Needs you",
   detail: "decision, stuck run" | "2 decisions, 1 stuck run" | "nothing", link: "messageboard://inbox"}
  {id: "ring.asked", value: n, fill: min(1, n/3), tone: "warn" (the theme's warm), title: "Asked" (MB-849: asks,
   ListAsked), detail: "request, question" | "3 requests, 1 question" | "nothing",
   link: "messageboard://asked" (the Inbox's For you, at its Asked of you group)}
  {id: "ring.working", value: busy, of: agents today (left out at 0), fill: busy/of, tone: "info",
   title: "Agents" (four across an iPhone: "Agents at work" no longer fit, MB-849; its sheet keeps that title),
   detail: "none right now" | "N busy", link: "messageboard://working"}
  {id: "ring.nodes", value: nodes online, of: all the workspace's nodes (left out at 0), fill: online/all, tone: "good",
   title: "Nodes", detail: "none yet" | "X of Y online", link: "messageboard://machines" (the list of machines and their nodes)}
needs_you: list, id "needs_you", style "cards", the first 3, or one `empty` when there are none:
  {id: "post_812", title: the thread's title, subtitle: the post's text, avatar: its author, at, icon, tone,
   badge: "Decision" | "Stuck" | "Offline", context: "#board-eng" | "DM", note: a decision's options,
   link: "messageboard://thread/40?post=812", swipe: [{id: "done", title: "Done", tone: "good"}]}
  icon and tone: a decision hand.point.up.left.fill and bad; a stuck run hourglass and bad; an offline one
  wifi.slash and bad. Questions and requests aren't here: they're Asked of you's (MB-849)
todos: checklist, id "todos", add {placeholder: "Add a todo"}, reorder true
done: list, id "done", style "lines", limit 5, all of today's, newest first:
  a result {id: "post_901", title: the post's first line as written, avatar, at, link}
  a task {id, title: "MB-12 · its title", icon: "checkmark.circle.fill", tone: "good", avatar: its owner,
   at: closed_at, link: "messageboard://item/MB-12"}
pinned (MB-624, pins.md): list, id "pinned", style "rows", your newest 10 pins, then text "pinned.all"
  ("[All pinned](pointman://pinned)"), or one `empty` when there are none:
  {id: "post_812", title: its excerpt, subtitle: "<thread> · <channel>", avatar, at: pinned_at, icon: "pin.fill",
   link: "pointman://thread/40?post=812" ("…&side=1": its side thread), swipe: [{id: "unpin", title: "Unpin", tone: "bad"}]}
```

The app shortens a line's title itself, as now (no ✅, @mentions or markdown).

The header (the date) is the app's own, above the sections. When every core section is empty, the app shows
"Nothing's waiting on you." as now.

**Today's badge** (MB-575; James, thread 649 [17188]): Today's row in the Mac's and the iPad's sidebars, and its tab
on the iPhone, show how many things are in Waiting on you, as Needs you's badge does (the Mac's red count, iOS's
badge), while your order has `needs_you`; none at 0. It counts the list `GET …/needs-you` answers and
`needs_you.changed` brings, which core makes Waiting on you's cards (the first three) and the Needs you ring from, so
it's the ring's number and moves with that event, whether Today is on screen or not. Done on a card takes it down
with the card.

### Your order (`app.today.sections`)

A person setting (settings/app.toml, config.md): a list of section ids, in the order shown. Not set means
`["rings", "needs_you", "todos", "done"]`; core's `pinned` is added as you choose. A section that isn't in the list
isn't shown. It's set in
app.toml or with `pointman config update --values app.today.sections=…`, and can differ by device or group (config.md, "Per
device and per group"): a phone can show fewer. There's no Edit Today in the apps (James, [8129]); Today follows the
setting as it changes. `GET …/today?available=1` adds `"available": [{id, title, from}]`: every section id you can
use, core's and those of the extensions on your machines, for the CLI to list.

### Inputs

What you do on a section goes to core as a block input (panes.md's input shapes), never a section of its own:

`POST /v1/workspaces/{ws}/today/input` `{section, block, input}` → 200 with that section again (its blocks), or
422 with `{"refused": {"reason"}}` when core says no. `input` is `{kind, …}`: `{kind: "check" | "uncheck" | "delete",
item}`, `{kind: "add", text, after?}`, `{kind: "edit", item, text}`, `{kind: "move", item, before? | after?}` or
`{kind: "swipe", item, action}`.

| Section | Input | Does |
|---|---|---|
| `todos` | `check {item}`, `uncheck {item}` | `done_at` set or cleared |
| `todos` | `add {text, after?}` | A new todo |
| `todos` | `edit {item, text}` | Its text |
| `todos` | `move {item, before? \| after?}` | Its place |
| `todos` | `delete {item}` | Gone |
| `needs_you` | `swipe {item, action: "done"}` | As `POST …/needs-you/{post}/done` |
| `pinned` | `swipe {item, action: "unpin"}`, `delete {item}` | As `DELETE …/pins/{post}` (one gone already: 200) |

The app shows each input's effect at once and keeps it unless core refuses (then puts it back and says why).
Opening a link is the app's alone and never goes to core.

### The Todos pane (MB-1252)

Your todos alone, beside anything else: the `inbox` pane with `list: "todos"` (panes.md). It's Today's own `todos` section
with its inputs, so what's done in one shows in the other. ⇧⌘K opens it on the Mac, or goes to the one open; What goes
here? has it on both apps. With `todos` not in your order, core sends none and the pane says where to turn them on.

## Blocks added (panes.md, "Blocks, version 2")

Any extension's pane can use these too.

- **`ring`** `{value, of?, fill (0–1), tone, title, detail, link?}`: a number in a ring filled by `fill`, its title
  and a line under it. Tapping opens `link`.
- **`checklist`** `{items: [{id, text, done, link?}], add: {placeholder} | null, reorder: bool}`: rows with a tick.
  Inputs: `check`, `uncheck`, `add`, `edit`, `move`, `delete` (as in the table above). With `add`, a field at the
  end adds one; with `reorder`, rows drag. A row's `link` opens with a tap on its text.
- **`list`**, more for each item: `link` (opens it), `avatar` (a handle, drawn as their face), `at` (an ISO time:
  a card says how long ago, a line the time of day), `context` (`#board-eng`, `DM`: after the badge on a card),
  `note` (a quieter last line, such as a decision's options), and `swipe: [{id, title, tone}]` (at most 2; a swipe
  or the context menu sends `swipe {item, action}`). And on the list: `limit`, the first `limit` items, then "Show
  all N" (the app's, no input); and `style`: `rows` (the default, as lists are now), `cards` (Today's Waiting on
  you) or `lines` (Today's Done today).

**Links:** `messageboard://thread/<id>?post=<id>`, `…/message/<id>`, `…/item/<id>`, and four new places:
`messageboard://inbox`, `…/asked` (the Inbox's Asked of you, MB-849), `…/working` (who's working now) and
`…/machines`. `https://` links open as
`app.links.open` says.

## Extensions' sections

An extension adds a section to Today with `[[today]]` in its manifest, naming one of its `[[panes]]`:

```toml
[[today]]
id = "reviews"           # the section is "ext:<extension id>/reviews"
title = "Reviews"
pane = "reviews"         # one of this extension's [[panes]]
target = {}              # what that pane is opened on
```

The node reports each extension's `[[today]]` with its catalogue (as it reports `[[panes]]`), and core lists them
in `available`. Drawn in Today, the pane is short: at most its first screen, then "Open" opens it as a pane.

- **Checked the same way** by core's manifest.py and the node (todaycore and todayext, [7965], [7967], [7968]):
  `id` as a pane's id (`^[a-z0-9][a-z0-9_-]{0,63}$`), once each; `title` 1–60 characters; `pane` one of its own
  `[[panes]]` with `format = "blocks"`, since Today opens it as a blocks pane; `target` a table (`{}` when left
  out), at most 4096 bytes as JSON as `POST …/panes` takes; at most 8 per extension. Core's catalogue refuses a
  manifest that breaks them; the node leaves out a section that does (its log says why) and runs the extension.
- **The report:** each `extensions[]` entry of the stream's `hello` and `update` has `today: [{id, title, pane,
  target}]`, left out when there are none. `id` is the manifest's own; core makes it `ext:<extension>/<id>`.

## The look stays Today's

James ([7955]): Today keeps the look it has now; building it from blocks mustn't change it.
- **Same look:** the blocks Today uses are drawn exactly as Today draws these things now. `ring` is TodayRing,
  in its row as now (stacked at accessibility sizes). `needs_you`'s rows are NeedsYouRow's cards on LookSurface, with
  SwipeToDone. `done`'s rows are TodayDoneRow and TodayClosedRow, with "Show all N". Section titles are Today's
  headlines, with the count beside Done today. The spacing and the 640 pt column are as now.
- **The same views:** the existing views are what draw these blocks (in panes too); there's no second, generic look
  for Today. An extension's section sits in that column with Today's spacing and headline.
- **The check:** renders of Today with the same state, before and after (light and dark, iPhone and iPad, the
  largest text size), match.

## Offline and speed

- The app keeps the last Today it drew on disk, and draws it at once at launch; the launch's `today` replaces it.
  Past midnight it keeps only what isn't the day's own (as Today does now: needs you, the machines).
- Inputs made offline wait and go in order once core is back.
- Today's p95 to the first frame with a cached Today stays where it is now.
