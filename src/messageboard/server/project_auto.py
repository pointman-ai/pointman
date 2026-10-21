"""Auto mode (MB-526; James, thread 14876 [14886]): a project that drives its agents through its linked tasks.

With a project's `auto` on:
- **Ready:** when an item moves into done or dropped, each open item that needs it, isn't held, and now has every
  need closed is ready: `items.ready_at`, from the first time. A blocker reopened and closed again looks at its
  agents again, and the alerts themselves keep anyone from hearing twice.
- **Who hears:** its doers, else its owner. Agents only: a person reads their own board.
- **Once they're free:** an agent is free with no task in the project's active category it's assigned to (the
  same rule: an owner whose task has doers isn't busy on it), and no ready item there it was told about and hasn't
  moved since: it hears about one at a time. Each time it's free after a move of one of its items there, or
  something of its becomes ready, it hears about its next ready item it hasn't heard about yet: by priority, then
  its milestone's target, then its own start or target, then the first ready (MB-532). The rest wait their turn.
- **Not before its start:** a ready task whose start is still to come isn't announced until that day (UTC).
- **Todo means ready** (MB-534; James, thread 14876 [15152]): a task in Todo whose needs are closed, or that has
  none, is ready once it's cooled down: COOLDOWN after it landed there or its needs or assignees changed
  (`items.todo_at`, projects.py). Backlog and triage are never announced: that's where tasks are edited. `due`,
  from core's clock every 30 s, tells agents when a cooldown ends or a start arrives.
- **Archived** (MB-537): a project archived is out of auto mode. READY skips its tasks, so nothing in it is
  announced and its items wake nobody, until it's restored.
- **The alert** is @board's post in the item's own thread (projects.thread_for; when it has none yet, the alert
  starts it, so the body's @mentions wake nobody), @mentioning them, which wakes them. The loop guard doesn't
  count it (waking.tick, meta `ready`): a chain of tasks isn't agents waking each other, and each item is
  announced once.
Who has heard about what is in the alerts themselves: the posts linked to the item with meta {"ready": {"for": […]}}.

`after_move` runs after every move, wherever project_evidence.after_move does, `switched_on` when a project's
auto turns on (projects.update), and `due` from the clock, each inside the caller's transaction. That's a write
transaction, which holds the board's one writer lock (pg.Connection.begin), so two moves never check the same item
at once: two blockers closing together are seen one after the other, and the second finds the item ready.
"""

from __future__ import annotations

import logging
import time

from . import board, db
from . import projects as pj

log = logging.getLogger("messageboard.projects")

CLOSED = ("done", "dropped")
WAITING = ("triage", "backlog", "todo")      # a ready item's agent hasn't started it yet
IS_AGENT = "m.kind = 'agent' AND m.despawned_at IS NULL"     # (m: members)
# an item's assignees: its doers, else its owner (m: a member's id, i: the item)
ASSIGNED = """(i.id IN (SELECT item_id FROM item_people WHERE role = 'doer' AND member_id = m.id)
               OR (i.owner_id = m.id AND NOT EXISTS (SELECT 1 FROM item_people p WHERE p.item_id = i.id
                                                     AND p.role = 'doer')))"""
OPEN = ", ".join(f"'{c}'" for c in pj.OPEN)
NEEDS_CLOSED = f"""NOT EXISTS (SELECT 1 FROM item_links l JOIN items t ON t.id = l.target_id
                              WHERE l.item_id = i.id AND l.kind = 'needs' AND t.category IN ({OPEN}))"""
# started: no start, or one that's come (i: the item; the day as `?`, today())
STARTED = "(i.start IS NULL OR i.start <= ?)"
COOLDOWN = 300      # seconds a task sits in Todo, its needs and assignees unchanged, before it's announced (MB-534)
# ready (MB-534; James, thread 14876 [15152]: "once they're moved to TODO the assumption is that they're ready to
# go"): in Todo, never triage or backlog, where tasks are still being edited; unheld; every need closed, or none;
# started; cooled down; and not in an archived project (MB-537). Its `?`s are ready_args()'s
READY = f"""i.level IN ('epic', 'task') AND i.category = 'todo' AND i.held IS NULL AND {NEEDS_CLOSED}
            AND {STARTED} AND COALESCE(i.todo_at, 0) <= ? AND {pj.LIVE}"""
# not yet announced to the agent (m)
UNHEARD = """NOT EXISTS (SELECT 1 FROM messages a WHERE a.item_id = i.id
                         AND (a.meta::jsonb #> '{ready,for}') @> jsonb_build_array(m.id))"""
# the order an agent hears about its ready items in (MB-532): priority (none is normal), its milestone's target,
# its own start or target (no date last), then the first ready and the manual order
NEXT = """CASE i.priority WHEN 'urgent' THEN 0 WHEN 'high' THEN 1 WHEN 'low' THEN 3 ELSE 2 END,
          (SELECT ms.target FROM milestones ms WHERE ms.id = i.milestone_id) NULLS LAST,
          COALESCE(i.start, i.target) NULLS LAST, COALESCE(i.ready_at, i.todo_at), i.rank, i.id"""


def after_move(conn, it: dict) -> list[int]:
    """After `it` (as it is now) moved: the items it was holding up that are ready now, and its agents who may be
    free now, each told of their next ready item in an auto-mode project. Returns the alerts posted."""
    who: set[tuple[int, int]] = set()        # (agent, project) to look at
    if it["category"] in CLOSED:
        # ready before too, if a need reopened and closed again: its agents are looked at again, or one freed
        # meanwhile (when it wasn't ready) would wait for some other move (shipwright, thread 14876 [14989])
        for x in conn.execute(f"""SELECT i.* FROM item_links l JOIN items i ON i.id = l.item_id
                                  JOIN items p ON p.id = i.project_id AND p.auto <> 0
                                  AND p.archived_at IS NULL
                                  WHERE l.kind = 'needs' AND l.target_id = ? AND i.level IN ('epic', 'task')
                                  AND i.category IN ({','.join('?' * len(WAITING))}) AND i.held IS NULL
                                  AND {NEEDS_CLOSED}""", (it["id"], *WAITING)).fetchall():
            conn.execute("UPDATE items SET ready_at = COALESCE(ready_at, ?) WHERE id = ?", (db.now(), x["id"]))
            who |= {(m, x["project_id"]) for m in assignees(conn, x["id"])}
    auto = conn.execute("SELECT 1 FROM items WHERE id = ? AND auto <> 0 AND archived_at IS NULL",
                        (it["project_id"],)).fetchone() \
        if it["project_id"] else None
    if auto:
        # its owner and doers: one whose last active item there just moved on is free now
        for (m,) in conn.execute(f"""SELECT m.id FROM members m WHERE {IS_AGENT} AND (m.id = ? OR m.id IN (
                                         SELECT member_id FROM item_people WHERE item_id = ? AND role = 'doer'))""",
                                 (it["owner_id"] or 0, it["id"])):
            who.add((m, it["project_id"]))
    return tell(conn, who)


def switched_on(conn, project_id: int) -> list[int]:
    """Auto mode just turned on, maybe in a project half done (cairn, thread 14876 [14986]): the ready check for
    the whole of it. Each item waiting to start, unheld, with needs that are all closed is ready, as of its last
    need's close, and each free agent with something ready hears about its next (next_for). Returns the alerts
    posted."""
    conn.execute(f"""UPDATE items i SET ready_at = COALESCE((SELECT MAX(t.closed_at) FROM item_links l
                                                             JOIN items t ON t.id = l.target_id
                                                             WHERE l.item_id = i.id AND l.kind = 'needs'), ?)
                     WHERE i.project_id = ? AND i.level IN ('epic', 'task') AND i.held IS NULL AND i.ready_at IS NULL
                     AND i.category IN ({','.join('?' * len(WAITING))}) AND {NEEDS_CLOSED}
                     AND EXISTS (SELECT 1 FROM item_links l WHERE l.item_id = i.id AND l.kind = 'needs')""",
                 (db.now(), project_id, *WAITING))
    who = {(m, project_id) for (m,) in conn.execute(
        f"""SELECT DISTINCT m.id FROM members m, items i WHERE i.project_id = ? AND {IS_AGENT} AND {ASSIGNED}
            AND {READY}""", (project_id, *ready_args()))}
    return tell(conn, who)


def tell(conn, who: set[tuple[int, int]]) -> list[int]:
    """Each (agent, project) that's free there hears about its next ready item: one post per item, naming all
    its agents that hear about it now."""
    told: dict[int, list[int]] = {}
    for m, project in sorted(who):
        if (x := next_for(conn, m, project)) is not None:
            told.setdefault(x, []).append(m)
    return [p for x, members in sorted(told.items()) if (p := alert(conn, x, members)) is not None]


def assignees(conn, item_id: int) -> list[int]:
    """Who hears an item is ready: its doers, else its owner; agents only."""
    return [r[0] for r in conn.execute(f"""SELECT m.id FROM members m, items i WHERE i.id = ? AND {IS_AGENT}
                                           AND {ASSIGNED} ORDER BY m.id""", (item_id,))]


def busy(conn, member_id: int, project_id: int) -> bool:
    """Something of the agent's is in progress in the project (a task in its active category it's assigned to: its
    doers, else its owner, as who hears is), or it was told an item there is ready and hasn't moved it since: it
    hears about one at a time. Tasks only (James: "no remaining in-progress tasks"): an active project is its own
    project_id, and an active epic is its tasks' container, so their owner would never be free (shipwright, thread
    14876 [15045]: AUTO's live check). And an owner whose task another agent does isn't busy on it (MB-532: editor
    owned PFE-12, which resolvedoc was doing)."""
    if conn.execute(f"""SELECT 1 FROM items i, members m WHERE m.id = ? AND i.project_id = ? AND i.level = 'task'
                        AND i.category = 'active' AND {ASSIGNED} LIMIT 1""", (member_id, project_id)).fetchone():
        return True
    return conn.execute(f"""SELECT 1 FROM items i JOIN messages a ON a.item_id = i.id
                            WHERE i.project_id = ? AND i.category IN ({','.join('?' * len(WAITING))})
                            AND (a.meta::jsonb #> '{{ready,for}}') @> jsonb_build_array(CAST(? AS BIGINT))
                            AND NOT EXISTS (SELECT 1 FROM item_moves v WHERE v.item_id = i.id AND v.at > a.created_at)
                            LIMIT 1""", (project_id, *WAITING, member_id)).fetchone() is not None


def next_for(conn, member_id: int, project_id: int) -> int | None:
    """The ready item the agent hears about next in the project, if it's free there: one still waiting to start,
    unheld, every need closed, its start come, and not yet announced to it, in NEXT's order (MB-532: by priority,
    milestone and date, so week-4 polish doesn't jump ahead of this week's work)."""
    if busy(conn, member_id, project_id):
        return None
    row = conn.execute(f"""SELECT i.id FROM items i, members m WHERE m.id = ? AND {IS_AGENT} AND i.project_id = ?
                           AND {READY} AND {ASSIGNED} AND {UNHEARD} ORDER BY {NEXT} LIMIT 1""",
                       (member_id, project_id, *ready_args())).fetchone()
    return row[0] if row else None


def candidates(conn) -> set[tuple[int, int]]:
    """Each (agent, project) with a ready item in an auto-mode project it hasn't heard about, and free there. A read
    alone, so core's clock takes the writer lock only when there's someone to tell."""
    pairs = {(m, p) for m, p in conn.execute(
        f"""SELECT DISTINCT m.id, i.project_id FROM items i JOIN items p ON p.id = i.project_id AND p.auto <> 0,
                   members m WHERE {READY} AND {IS_AGENT} AND {ASSIGNED} AND {UNHEARD}""", ready_args())}
    return {(m, p) for m, p in pairs if not busy(conn, m, p)}


def due(conn) -> list[int]:
    """Core's clock, every 30 s (MB-532, MB-534): no move marks a task's cooldown ending or its start arriving, so
    this does. Each free agent with something newly ready hears about its next one. Returns the alerts posted."""
    return tell(conn, candidates(conn))


def ready_args() -> tuple[str, float]:
    """READY's `?`s: the day it is, and when a task in Todo has cooled down by."""
    return today(), db.now() - COOLDOWN


def today() -> str:
    """The day it is, UTC, as items' starts are written (YYYY-MM-DD)."""
    return time.strftime("%Y-%m-%d", time.gmtime(db.now()))


def alert(conn, item_id: int, members: list[int]) -> int | None:
    """@board's post in the item's own thread telling its agents it's ready, and what to do with it. The post, or
    None when @board's handle is someone else's."""
    from .thread_status import board_member

    me = board_member(conn)
    if me is None:
        log.warning("auto mode: no @board to say item_%s is ready", item_id)
        return None
    x = pj.item(conn, conn.execute("SELECT workspace_id FROM items WHERE id = ?", (item_id,)).fetchone()[0], item_id)
    ref = x["ref"] or f"item_{x['id']}"
    needs = conn.execute("""SELECT t.ref, t.id, t.state FROM item_links l JOIN items t ON t.id = l.target_id
                            WHERE l.item_id = ? AND l.kind = 'needs' ORDER BY t.rank, t.id""", (x["id"],)).fetchall()
    k = pj.kind(conn, x["workspace_id"], x["kind"])
    first = {}
    for s in k["states"]:
        first.setdefault(s["category"], s["name"])
    reviewed = conn.execute("SELECT 1 FROM item_people WHERE item_id = ? AND role = 'reviewer' LIMIT 1",
                            (x["id"],)).fetchone() is not None and "review" in first
    finish = f"{first['review']} when it's finished (it has reviewers)" if reviewed else \
        f"{first.get('done', 'Done')} when it's finished"
    handles = " ".join("@" + board.member(conn, m)["handle"] for m in members)
    why = f": {closed_words(needs)}" if needs else ""        # a Todo task that waits on nothing (MB-534)
    text = (f"{handles} **{ref}** is ready{why}. Move it to {first.get('active', 'In progress')}, "
            f"pass task_id=\"{ref}\" on your posts about it, and move it to {finish}.")
    meta = {"ready": {"item": f"item_{x['id']}", "for": members}}
    had = x["thread_id"]
    thread = pj.thread_for(conn, x, me, first=text, meta=meta)     # (new: the alert is its first post)
    if thread != had:
        return thread
    return board.post(conn, board.message(conn, thread)["channel_id"], me, text, thread_id=thread, item_id=x["id"],
                      meta=meta)


def closed_words(needs) -> str:
    """"PFE-11 is done", "PFE-10 and PFE-11 are done, PFE-9 is cancelled": an item's needs by their states."""
    by_state: dict[str, list[str]] = {}
    for n in needs:
        by_state.setdefault(n["state"].lower(), []).append(n["ref"] or f"item_{n['id']}")
    parts = []
    for state, refs in by_state.items():
        said = refs[0] if len(refs) == 1 else ", ".join(refs[:-1]) + " and " + refs[-1]
        parts.append(f"{said} {'is' if len(refs) == 1 else 'are'} {state}")
    return ", ".join(parts)
