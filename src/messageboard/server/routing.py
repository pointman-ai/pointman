"""Which agent a person's post with no @mention wakes (thread 868). Today's rule (James, [3843], 7 Oct): continuing
your own post that @mentioned agents, them; otherwise the last agent to post in the thread. When it finds no one,
every agent in the thread wakes, as before.

**The router on the nodes decides (MB_ROUTER_NODES, JEV-58; James picked it, thread 25460 [42092]):** the
fine-tuned router judges each such post: should anyone answer it (the gate), and who (the router). Core asks with a
`router.decide` job (`ask`) for the machine the post was written on, or, for a post from the apps (no machine), the
first of MB_ROUTER_APP_NODES that's on and runs the `router` extension. Posting never waits for it; the post's wakes
do (`wakes`): up to LIMIT seconds after it was posted (James's call, JEV-59 [43015]: 10 s). Its answer in by then,
the router's pick wakes, with the backup when the pick's machine is off, or no one when the gate says no one needs
to answer. No answer by then (its node failed, was slow or isn't on), today's rule wakes, and the row says so
(`decided_by`), as health does (`health`). When the node answers (`settle`), pipeline P1 (routing_p1.json,
`decide`) makes the decision:
- the gate: someone answers when p_reply >= its cutoff;
- the rule's pick stands where it's near-certain (continuation, one agent);
- among several agents, a logistic combiner of the model's score and the rule's signals picks one;
- with no agent in the thread yet, the model's top score among the channel's agents picks one.
If a picked agent's machine is off, the backup is the online agent the model scores highest: among the candidates, and
the backup agents of MB_ROUTER_BACKUPS (`backups`), which the node also scores whenever a candidate's machine is off
(James's backup rule, JEV-38: the agent closest to the work on a machine that's on, even outside the thread).
**The combiner's weights are the answering model's** (JEV-87): routing_p1.json has an entry for each model a node may
run (jev-v3-fit; jev-v3-fit-1call, which scores the gate and the route in one call), as each is fitted to its own
model's scores, and the answer's `model` picks it. So switching a node's model, or back, is that node's setting only.
An answer from a model with no entry is no answer: today's rule wakes, and the node shows failing on health.

Only the posts today's rule decides are held for the router: a person's main-stream post with no @mention that replies
to no one (board.WAKE_RULES' `thread`). A reply to an agent's post and a post in a side thread an agent follows wake
it at once, as before (`decides`). A pick or backup outside the thread is woken through its inbox (board.WAKE_RULES'
`routed`), which holds the post for every agent on its row while its router may still answer, so nothing moves that
agent's inbox past it meanwhile.

routing_log keeps, for each post, today's wakes (`woken`: everyone today's rule and the other wake rules would wake)
beside the router's decision, which node judged it, how long it took, and what decided (`decided_by`: only for the
posts it decides; a side thread's or a reply's is judged and logged, but in shadow, NULL). It also keeps the node's
calibrated numbers (router 0.1.6: `confidence` across the candidates, `p_reply_calibrated`), which nothing decides on:
the gate and the combiner read the raw `p_reply` and `scores`. `report` reads it back.

**What v1 reads is the bench's plan, not `plan`'s** (`bench_plan`): the previous post is the newest in the post's own
stream (the main stream, or its side thread with that side thread's root), as v1 was trained and scored on WakeBench,
and as the next model's data is built. The source of truth is the agent-router experiment: baseline.py's plan()
(streams from boardlib.skey) for the state and the rule, combine.py's signals() for the case and the combiner's
features, pipelines.py's route() and decide() for P1. Change those and this together. A post right after an extension
robot's that named agents (a page comment @spacesheep hands on) continues with them, as after your own (`relays`,
JEV-61; baseline.relays()). **P1 v2** (JEV-64) adds two whole-thread signals, `wrec` and `hours`
(scripts-editor/jev64_refit.py's extra()), refitted on the fit model's calibration-week scores (jev64_fit_p1v2.py
writes routing_p1.json). `plan` and `wakes` stay today's rule. **MB_ROUTER_INPUT=v3** shows up to 10 earlier posts
of that stream (baseline.py with ROUTER_CONTEXT=fit), and the node drops the oldest while the route input is over 512
tokens (datasize/ctxfit.py's fit()), as the fit model was trained (JEV-47).

**At most CANDIDATES_MAX candidates (`capped`, JEV-44):** a long thread offers every agent that ever posted in it (127
in "Fine-tuning Jev", ~10 s a decision), and no training post offered more than 20. The node gets the rule's agents,
then those whose latest post in the thread is newest, listed in join order, so a list of 20 or fewer is unchanged.
"""

from __future__ import annotations

import json
import logging
import math
import re
from dataclasses import dataclass
from pathlib import Path

from ..env import env
from . import db, names

log = logging.getLogger("messageboard.routing")

MENTION = re.compile(r"(?<![\w@/.`])@([a-z0-9][a-z0-9_-]*)")
CHANNEL_RECENT = 300        # a thread with no agents yet: candidates are the agents among the channel's last posts
CANDIDATES_MAX = 20         # the most agents a node scores for a post: the most any post offered in training (JEV-44)

KIND = "router.decide"      # the router extension's command on a node (its answer: settle)
EXTENSION = "router"
BY = "routing"              # who asks for those jobs: core itself, so they're never listed (v1/jobs.SHOWN) or posted about
WAIT = 120                  # seconds for a node to take a post's job; then it's cancelled and the post's row says so
RUN_WAIT = 600              # seconds for an answer once a node has taken it: a cold model load (the Air's took 120 s)
                            # is still logged, so it's waited for; a node that drops it gets it again when back
LIMIT = 10                  # seconds a post's wakes wait for its router, from when it was posted (James, JEV-59)
HEALTH_SECONDS = 3600       # health shows the posts of the last hour its router didn't answer in time (`health`)
APP_NODES = ""              # MB_ROUTER_APP_NODES's default: where posts from the apps are judged, the first that's on
BACKUPS = ""                # MB_ROUTER_BACKUPS's default: agents the backup can be beyond the post's candidates
INPUTS = ("v1", "v2", "v3") # MB_ROUTER_INPUT: what the model reads (model_input)
EARLIER = {"v3": 10}        # the most earlier posts each input shows (bench_plan); the others show the previous one
FEATS = ("last", "reply", "recency", "count", "named", "wrec", "hours")  # P1's signals, after the model's two (combine)
HOURS_MAX = 72              # `hours` is capped here, and an agent with no post in the thread counts as this long ago
COMMAND_POSTS = frozenset({"pin", "spawn", "github_watch", "refused_command"})     # is_command


def load_p1(path: Path) -> dict:
    """routing_p1.json: the gate's cut-off, one for every model, as `ask` sends it before a node says which model it
    runs; and the combiner's weights for each model a node may run (`models`, JEV-87), as each is fitted to its own
    model's scores. Every model's weights are in the same signals' order (`features`: the model's two, then FEATS)."""
    p1 = json.loads(path.read_text(encoding="utf-8"))
    for model, w in p1["models"].items():
        if not len(w["coef"]) == len(p1["features"]) == 2 + len(FEATS):
            raise ValueError(f"{path.name}: {model}'s combiner has {len(w['coef'])} weights for "
                             f"{len(p1['features'])} features; P1 reads {2 + len(FEATS)}")
    return p1


P1 = load_p1(Path(__file__).with_name("routing_p1.json"))


def wakeable(conn) -> dict[str, dict]:
    """Agents a post can wake (on a wake list, not despawned), not the machines' own members."""
    machines = {r[0] for r in conn.execute("SELECT member_id FROM tokens WHERE role IN ('daemon', 'agent')")}
    rows = conn.execute(f"SELECT *, {names.member_machines()} FROM members WHERE kind = 'agent' AND wake = 1 AND despawned_at IS NULL").fetchall()
    return {r["handle"]: dict(r) for r in rows if r["id"] not in machines}


def describe(member: dict) -> str:
    return " ".join((member.get("description") or member["handle"]).split())[:220]


def is_command(meta: dict | None) -> bool:
    """Whether a post (its meta) is a command's: what one posted, or the words of one refused. By what the command
    left, not by a leading "/": a post that only starts with one (a file's path) is an ordinary post."""
    return bool(COMMAND_POSTS & set(meta or {}))


def plan(conn, message_id: int) -> dict | None:
    """What routing would consider for a post: None if it's not one routing decides (a mention, a DM,
    an agent's post, a command)."""
    m = conn.execute("SELECT * FROM messages WHERE id = ?", (message_id,)).fetchone()
    if m is None or m["deleted"] or m["kind"] != "message" or is_command(db.loads(m["meta"], {})):
        return None
    author = conn.execute(f"SELECT *, {names.member_machines()} FROM members WHERE id = ?",
                          (m["author_id"],)).fetchone()
    channel = conn.execute("SELECT * FROM channels WHERE id = ?", (m["channel_id"],)).fetchone()
    if author["kind"] != "human" or channel["kind"] == "dm":
        return None
    if conn.execute("SELECT 1 FROM mentions WHERE message_id = ?", (message_id,)).fetchone():
        return None
    root_id = m["thread_id"] or m["id"]
    before = conn.execute("""SELECT m.id, m.body, a.handle, a.kind FROM messages m JOIN members a ON a.id = m.author_id
                             WHERE (m.id = ? OR m.thread_id = ?) AND m.id < ? AND m.deleted = 0 ORDER BY m.id""",
                          (root_id, root_id, message_id)).fetchall()
    wake = wakeable(conn)
    participants = list(dict.fromkeys(r["handle"] for r in before if r["kind"] == "agent" and r["handle"] in wake))
    rules: list[str] = []
    if before and before[-1]["kind"] == "human":               # you, continuing a post that named agents
        from . import board      # (it's imported by what imports this module)
        rules = list(dict.fromkeys(h for h in MENTION.findall(board.slugged(conn, None, before[-1]["body"] or ""))
                                   if h in wake))
    if not rules:
        last = next((r["handle"] for r in reversed(before) if r["handle"] in wake), None)
        rules = [last] if last else []
    candidates = participants or list(dict.fromkeys(
        r[0] for r in conn.execute("""SELECT a.handle FROM messages m JOIN members a ON a.id = m.author_id
                                      WHERE m.channel_id = ? AND m.id < ? AND a.kind = 'agent'
                                      ORDER BY m.id DESC LIMIT ?""", (m["channel_id"], message_id, CHANNEL_RECENT))
        if r[0] in wake))
    title = conn.execute("SELECT title FROM messages WHERE id = ?", (root_id,)).fetchone()[0] or ""
    lines = [f"Thread “{title}” in #{channel['name']}."]
    if before and m["thread_id"]:
        lines.append(f"Previous post, by @{before[-1]['handle']}: {' '.join((before[-1]['body'] or '').split())[:300]}")
    lines.append(f"New post, by @{author['handle']}: {' '.join((m['body'] or '').split())[:700]}")
    return {"message_id": message_id, "today": participants, "rules": rules, "candidates": candidates,
            "state": "\n".join(lines), "labels": {h: describe(wake[h]) for h in candidates}}


@dataclass(frozen=True)
class Held:
    """A post whose router hasn't answered yet: its wakes wait until `until` (posted + LIMIT), or its answer."""
    until: float


_DECIDED: dict[int, tuple[str, ...] | None] = {}
# a held post's rule, and whether routing decides it (its plan), while it waits: every agent's inbox looks at it on
# every commit for up to LIMIT, and its plan only reads what was posted before it
_HELD: dict[int, tuple[tuple[str, ...] | None, bool]] = {}


def deciding() -> bool:
    """Whether the router decides wakes: MB_ROUTER_NODES, with an MB_ROUTER_INPUT the loop that asks can start with
    (app.routing_on_the_nodes). Off, or that loop not started: today's rule alone, and no post waits for an answer
    that can't come."""
    from . import settings

    if not settings.on("ROUTER_NODES"):
        return False
    try:
        input_version()
    except settings.SettingError:
        return False
    return True


def decides(m) -> bool:
    """Whether the router decides a post's wakes, which wait for it: a main-stream post that replies to no one
    (board.WAKE_RULES' `thread`, and `routed` for a pick outside the thread). A post in a side thread, or a reply,
    wakes at once as before: its router still judges it, in shadow, and its row's decided_by stays NULL, so neither
    health nor the counts take it for the router's (jevcore, thread 25460 [43114])."""
    return m["side_of"] is None and m["reply_to"] is None


def wakes(conn, message_id: int, now: float | None = None) -> tuple[str, ...] | None | Held:
    """Who a person's post with no @mention wakes: these agents, None for every agent in the thread (a post routing
    doesn't decide, or one today's rule finds no one for), or Held while its router may still answer (`decided`). A
    decided post's answer never changes, so it's kept (per process: a core has one database): this runs for every
    agent's inbox on every commit."""
    if message_id not in _DECIDED:
        if message_id in _HELD:
            rule, routed = _HELD[message_id]
        else:
            p = plan(conn, message_id)
            rule, routed = tuple(p["rules"]) if p and p["rules"] else None, p is not None
        answer = decided(conn, message_id, rule, now) if routed and deciding() else rule
        if isinstance(answer, Held):
            if len(_HELD) > 500:
                _HELD.clear()
            _HELD[message_id] = (rule, routed)
            return answer
        _HELD.pop(message_id, None)
        if len(_DECIDED) > 5000:
            _DECIDED.clear()
        _DECIDED[message_id] = answer
    return _DECIDED[message_id]


def decided_by(row) -> str | None:
    """What decides a logged post's wakes, for one it `decides`: `router`, its answer in within LIMIT of the post;
    `no machine`, no node could judge it when it was posted; `no answer`, its node failed, gave up or answered later
    than that; None while it still may answer in time. A pure function of the row, so the wakes and the log always
    agree."""
    if row["p_reply"] is not None:
        return "router" if row["total_ms"] is not None and row["total_ms"] <= LIMIT * 1000 else "no answer"
    if row["error"] is not None:
        return "no machine" if row["node"] is None else "no answer"
    return None


def decided(conn, message_id: int, rule: tuple[str, ...] | None, now: float | None = None
            ) -> tuple[str, ...] | None | Held:
    """A post the router decides: its pick, with the backup when there's one (nobody when the gate says no one needs
    to answer); today's rule (`rule`) when no answer came in time; Held until posted + LIMIT while one still may."""
    row = conn.execute("""SELECT m.created_at AS posted, r.message_id, r.p_reply, r.total_ms, r.error, r.node, r.pick,
                                 r.backup
                          FROM messages m LEFT JOIN routing_log r ON r.message_id = m.id WHERE m.id = ?""",
                       (message_id,)).fetchone()
    by = decided_by(row) if row["message_id"] is not None else None
    if by == "router":
        return tuple(dict.fromkeys([*(json.loads(row["pick"] or "[]")), *([row["backup"]] if row["backup"] else [])]))
    if by is None and (db.now() if now is None else now) < row["posted"] + LIMIT:
        return Held(row["posted"] + LIMIT)
    return rule


# ---------------------------------------------------------------- asking the nodes

def _stream(row) -> int | None:
    """Which stream of its thread a post is in: its side thread's root, or None for the main stream (boardlib.skey)."""
    return row["side_of"] if row["side_of"] and row["side_of"] != row["id"] else None


def bench_plan(conn, m, candidates: list[str], wake: dict[str, dict], earlier: int = 1) -> dict:
    """What v1 reads for a post `plan` decides, and what P1 decides from, built as the bench built them (the module's
    docstring names the files): the state's lines, the rule's case and pick, the candidates the node scores (`plan`'s,
    `capped`), and each one's signals for the combiner. The state shows the `earlier` posts before it in its stream,
    oldest first, each cut to 300 characters: the newest as "Previous post", the others as "Earlier post"."""
    root_id = m["thread_id"] or m["id"]
    before = conn.execute("""SELECT m.id, m.body, m.side_of, m.created_at, a.handle, a.kind, a.extension FROM messages m
                             JOIN members a ON a.id = m.author_id
                             WHERE (m.id = ? OR m.thread_id = ?) AND m.id < ? AND m.deleted = 0 ORDER BY m.id""",
                          (root_id, root_id, m["id"])).fetchall()
    stream = [q for q in before if _stream(q) == _stream(m) or q["id"] == m["side_of"]]
    prev = stream[-1] if stream else (before[-1] if before else None)
    from . import board          # (it's imported by what imports this module)
    slug = board.slugger(conn)   # `@Atlas [Grokbot]` read as its handle (MB-948)
    rules: list[str] = []
    if prev is not None and relays(prev):                       # continuing your post that named agents
        rules = [h for h in dict.fromkeys(MENTION.findall(slug(prev["body"] or ""))) if h in wake]
    case = "continuation" if rules else None
    if not rules:
        last = next((q["handle"] for q in reversed(stream or before) if q["handle"] in wake), None)
        rules = [last] if last else []
    candidates = capped(candidates, before, rules)
    case = case or ("no agent yet" if not rules else "one agent" if len(candidates) == 1 else "several agents")
    order = [q["handle"] for q in reversed(stream or before) if q["handle"] in wake]
    recency = {h: i for i, h in enumerate(dict.fromkeys(order))}
    # P1 v2 (JEV-64): the same from the whole thread, side threads too, so a stale main-stream poster in a thread that
    # talks in side threads doesn't keep `last` and `recency` to itself: its rank there, and hours since its newest post
    seen = [q for q in before if q["handle"] in wake]
    wrank = {h: i for i, h in enumerate(dict.fromkeys(q["handle"] for q in reversed(seen)))}
    newest = {q["handle"]: q["created_at"] for q in seen}
    replied = conn.execute("SELECT a.handle FROM messages x JOIN members a ON a.id = x.author_id WHERE x.id = ?",
                           (m["reply_to"],)).fetchone() if m["reply_to"] else None
    named = {h for q in before if q["kind"] == "human" for h in MENTION.findall(slug(q["body"] or ""))}
    feats = {h: {"last": float(h in rules), "reply": float(replied is not None and h == replied[0]),
                 "recency": 1 / (1 + recency.get(h, 9)), "count": math.log1p(order.count(h)),
                 "named": float(h in named), "wrec": 1 / (1 + wrank.get(h, 9)),
                 "hours": math.log1p(min((m["created_at"] - newest[h]) / 3600, HOURS_MAX) if h in newest
                                     else HOURS_MAX)}
             for h in candidates}
    title = conn.execute("SELECT title FROM messages WHERE id = ?", (root_id,)).fetchone()[0] or ""
    channel = conn.execute("SELECT name FROM channels WHERE id = ?", (m["channel_id"],)).fetchone()[0]
    author = conn.execute("SELECT handle FROM members WHERE id = ?", (m["author_id"],)).fetchone()[0]
    lines = [f"Thread “{title}” in #{channel}."]
    for q in (stream or before)[-earlier:] if prev is not None else []:
        word = "Previous" if q["id"] == prev["id"] else "Earlier"
        lines.append(f"{word} post, by @{q['handle']}: {' '.join((q['body'] or '').split())[:300]}")
    lines.append(f"New post, by @{author}: {' '.join((m['body'] or '').split())[:700]}")
    return {"case": case, "rules": rules, "candidates": candidates, "feats": feats, "lines": lines}


def relays(q) -> bool:
    """Whether a post's @mentions are a person's naming agents, so a post of theirs right after it continues with
    them: a person's own, or what an extension's robot brings in for them (@spacesheep handing a page comment to its
    agent, JEV-61), not @board's notices or a machine's. Training's rule reads persons' posts alone; its data has no
    post with no @mention after a robot's, so the bench's numbers don't move."""
    return q["kind"] == "human" or (q["kind"] == "robot" and bool(q["extension"]))


def capped(candidates: list[str], before, rules: list[str]) -> list[str]:
    """At most CANDIDATES_MAX of a post's candidates: the rule's agents (a continuation's named ones, however long ago
    they posted), then those whose latest post in the thread (`before`) is newest; a thread with no agents yet keeps
    its channel's, newest first as `plan` lists them. They stay in the candidates' order (join order), so a list
    that fits is exactly as before."""
    if len(candidates) <= CANDIDATES_MAX:
        return candidates
    pool = set(candidates)
    keep = [h for h in rules if h in pool]
    ranked = dict.fromkeys([*keep, *(q["handle"] for q in reversed(before) if q["handle"] in pool), *candidates])
    chosen = set(list(ranked)[:max(CANDIDATES_MAX, len(keep))])
    return [h for h in candidates if h in chosen]


def machine_of(member: dict | None) -> str | None:
    from . import permissions

    return permissions.machine_of(member) if member else None


def input_version() -> str:
    """MB_ROUTER_INPUT, v1 unless it's set: anything else is an error that names it."""
    from . import settings

    version = env("ROUTER_INPUT", "v1")
    if version not in INPUTS:
        raise settings.SettingError(f"{settings.given('ROUTER_INPUT')}={version!r}: it's v1, v2 or v3")
    return version


def model_input(lines: list[str], candidates: list[str], wake: dict[str, dict], online: set[str],
                version: str) -> tuple[str, list[str]]:
    """The state the model reads and the candidates it scores. v1: as it was trained, every candidate. v2 (the next
    model's data): a last line naming the candidates whose machine is off, `Offline now: @a, @b (nixos); @c (mac-m4)`
    (grouped by machine in the order of each group's first agent), and those agents left out; no line when all are on.
    v3: v2 with up to EARLIER["v3"] earlier posts in `lines` (bench_plan); the node drops the oldest while the route
    input is over the model's 512 tokens, keeping one."""
    off: dict[str, list[str]] = {}
    if version != "v1":
        for h in candidates:
            machine = machine_of(wake.get(h))
            if machine and machine not in online:
                off.setdefault(machine, []).append(h)
    if not off:
        return "\n".join(lines), list(candidates)
    line = "Offline now: " + "; ".join(f"{', '.join('@' + h for h in hs)} ({mc})" for mc, hs in off.items())
    gone = {h for hs in off.values() for h in hs}
    return "\n".join([*lines, line]), [h for h in candidates if h not in gone]


def woken(conn, m, p: dict, wake: dict[str, dict]) -> list[str]:
    """Everyone a person's post with no @mention wakes today (board.WAKE_RULES and wake_item): the agent it replies to,
    the agents following its side thread, those its `needs` names, and for a main-stream post that replies to nothing,
    the thread's agents `wakes` leaves (its rules', else all of them)."""
    out: list[str] = []
    if m["reply_to"]:
        out += [r[0] for r in conn.execute("SELECT a.handle FROM messages x JOIN members a ON a.id = x.author_id "
                                           "WHERE x.id = ?", (m["reply_to"],))]
    if m["side_of"]:
        out += [r[0] for r in conn.execute("""SELECT a.handle FROM side_follows f JOIN members a ON a.id = f.member_id
                                              WHERE f.root_id = ? AND f.followed_at <= ? ORDER BY f.followed_at, a.id""",
                                           (m["side_of"], m["created_at"]))]
    elif not m["reply_to"]:
        out += [h for h in p["today"] if not p["rules"] or h in p["rules"]]
    needs = [i for i in (db.loads(m["meta"], {}) or {}).get("needs") or [] if isinstance(i, int)]
    if needs:
        out += [r[0] for r in conn.execute(f"SELECT handle FROM members WHERE id IN ({','.join('?' * len(needs))})",
                                           needs)]
    return [h for h in dict.fromkeys(out) if h in wake]


def app_nodes() -> list[str]:
    """MB_ROUTER_APP_NODES: the machines that judge posts from the apps, in order (none: today's rule alone)."""
    return [x.strip() for x in (env("ROUTER_APP_NODES", APP_NODES) or "").split(",") if x.strip()]


def backups(meant: list[str], candidates: list[str], wake: dict[str, dict], online: set[str]) -> list[str]:
    """The backup agents a post's node scores beside its candidates: none while every agent it's meant for (`meant`:
    its candidates and the rule's) is on a machine that's on, as no backup is needed; else MB_ROUTER_BACKUPS's agents
    (in its order) that a post can wake, that aren't candidates already, and whose machine is on."""
    if all(machine_of(wake.get(h)) in online | {None} for h in meant):
        return []
    named = dict.fromkeys(x.strip().lstrip("@") for x in (env("ROUTER_BACKUPS", BACKUPS) or "").split(",") if x.strip())
    return [h for h in named if h in wake and h not in candidates and machine_of(wake[h]) in online]


def node_for(conn, machine: str | None) -> tuple[str | None, str | None]:
    """Where a post is judged: (the machine, None), or (None, why it isn't). Its own machine if that's on and runs the
    router; one from the apps (no machine) on the first of MB_ROUTER_APP_NODES that is, or nowhere when that's empty."""
    from . import ext_commands, needs

    ready = set(ext_commands.machines_running(conn, EXTENSION)) & needs.online_machines(conn)
    if machine:
        return (machine, None) if machine in ready else (None, f"{machine} isn't on with the {EXTENSION} extension")
    order = app_nodes()
    if not order:
        return None, "posts from the apps keep today's rule alone (MB_ROUTER_APP_NODES is empty)"
    return next(((x, None) for x in order if x in ready),
                (None, f"none of {', '.join(order)} is on with the {EXTENSION} extension"))


def ask(conn, message_id: int) -> int | None:
    """A post routing decides: its row in routing_log with today's wakes, and its `router.decide` job for the node that
    judges it. The job's id; None for a post routing doesn't decide, one logged already, or one no node can judge
    now (its row says why)."""
    from . import needs

    p = plan(conn, message_id)
    if p is None:
        return None
    m = conn.execute(f"SELECT *, {names.machine_named('messages.machine_id')} FROM messages WHERE id = ?",
                     (message_id,)).fetchone()
    wake = wakeable(conn)
    version = input_version()
    b = bench_plan(conn, m, p["candidates"], wake, EARLIER.get(version, 1))
    online = needs.online_machines(conn)
    state, candidates = model_input(b["lines"], b["candidates"], wake, online, version)
    extra = backups([*b["candidates"], *b["rules"]], b["candidates"], wake, online)
    labels = [*candidates, *extra]
    node, why = node_for(conn, m["machine"])
    workspace = conn.execute("SELECT workspace_id FROM channels WHERE id = ?", (m["channel_id"],)).fetchone()[0]
    signals = {"rules": b["rules"], "feats": b["feats"], "candidates": candidates, "backups": extra}
    today = woken(conn, m, p, wake)
    t = db.now()
    with db.transaction(conn):
        if conn.execute("""INSERT INTO routing_log (message_id, created_at, today, rules, candidates, wakes, rule_case,
                                                    input, signals, node, error, decided_by)
                           VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) ON CONFLICT (message_id) DO NOTHING
                           RETURNING message_id""",
                        (message_id, t, json.dumps(p["today"]), json.dumps(p["rules"]), json.dumps(b["candidates"]),
                         json.dumps(today), b["case"], version, json.dumps(signals), node,
                         why, "no machine" if node is None and decides(m) else None)
                        ).fetchone() is None or node is None:
            return None
        # the router runs where it picks, and wherever backups are added, so the backup is ranked by its scores.
        # `order` keeps the candidates' order, the one the model was trained on (JEV-71): a node hands params to its
        # extension as a protobuf Struct, a map whose keys come out in a new order each time, and a list keeps it
        described = {h: describe(wake[h]) for h in labels}
        params = {"post": f"post_{message_id}", "state": state, "candidates": described, "order": list(described),
                  "need_router": (b["case"] in ("several agents", "no agent yet") and len(candidates) >= 2)
                                 or (bool(extra) and len(labels) >= 2),
                  "cutoff": P1["cutoff"]}
        rid = conn.execute("""INSERT INTO requests (kind, params, created_by, machine_id, workspace_id, created_at,
                                                    updated_at) VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                           (KIND, db.dumps(params), BY, names.known_machine(conn, node), workspace, t, t)).fetchone()[0]
        conn.execute("UPDATE routing_log SET job = ? WHERE message_id = ?", (rid, message_id))
    log.info("routing [%d]: %s, today's rule wakes %s; asked %s (job %d)", message_id, b["case"], today, node, rid)
    return rid


def combine(score: float, top: bool, f: dict, w: dict) -> float:
    """P1's combiner: how likely a candidate is the one to answer, from the model's score and the rule's signals, with
    the weights `w` fitted to that model's scores (routing_p1.json's entry for it)."""
    s = min(max(score, 1e-6), 1 - 1e-6)
    x = [math.log(s / (1 - s)), float(top), *(f[k] for k in FEATS)]
    return 1 / (1 + math.exp(-(w["intercept"] + sum(c * v for c, v in zip(w["coef"], x)))))


def decide(case: str, rules: list[str], candidates: list[str], feats: dict, p_reply: float, scores: dict[str, float],
           up: set[str], backups: list[str] = (), *, model: str) -> dict:
    """P1 for one post: whether anyone answers (`says`), whom it wakes (`pick`, none when the gate says no one), and,
    when a pick's machine is off (not in `up`), the backup: of the candidates and `backups` whose machine is on, the
    one the model scores highest (else the candidate who posted most recently). Only candidates are picked, and only
    they go through the combiner: it reads their thread's signals, which `backups` have none of, with the weights of
    the `model` that scored them (one P1 has an entry for: `settle` checks)."""
    says = p_reply >= P1["cutoff"]
    scored = {h: scores[h] for h in candidates if h in scores}
    combined: dict[str, float] = {}
    pick: list[str] = []
    if says:
        if case in ("continuation", "one agent"):
            pick = list(rules)
        elif case == "several agents" and len(scored) >= 2:
            top = max(scored, key=scored.get)
            w = P1["models"][model]
            combined = {h: combine(scored.get(h, 1e-6), h == top, feats[h], w) for h in candidates}
            pick = [max(candidates, key=combined.get)]
        elif case == "no agent yet":
            pick = [max(scored, key=scored.get)] if scored else candidates[:1] if len(candidates) == 1 else []
        else:
            pick = list(rules)
    off = [h for h in pick if h not in up]
    backup = None
    if off:
        options = [h for h in dict.fromkeys([*candidates, *backups]) if h in up and h not in pick]
        by = {h: scores[h] for h in options if h in scores} or {h: feats[h]["recency"] for h in options if h in feats}
        backup = max(options, key=lambda h: by.get(h, -1.0)) if options else None
    return {"says": says, "pick": pick, "backup": backup, "pick_online": not off,
            "combined": {h: round(v, 4) for h, v in combined.items()}}


def _answer(result) -> tuple[dict | None, str | None]:
    """A node's answer as P1 takes it, or why it can't."""
    if not isinstance(result, dict):
        return None, "the node's answer isn't a record"
    p = result.get("p_reply")
    if isinstance(p, bool) or not isinstance(p, (int, float)) or not 0 <= p <= 1:
        return None, f"p_reply {p!r} isn't a number from 0 to 1"
    scores = result.get("scores") or {}
    if not isinstance(scores, dict) or any(isinstance(v, bool) or not isinstance(v, (int, float))
                                           for v in scores.values()):
        return None, "scores aren't {handle: number}"
    number = lambda k: float(result[k]) if isinstance(result.get(k), (int, float)) \
        and not isinstance(result.get(k), bool) else None  # noqa: E731
    text = lambda k, n: str(result[k])[:n] if result.get(k) not in (None, "") else None   # noqa: E731
    share = lambda v: isinstance(v, (int, float)) and not isinstance(v, bool) and 0 <= v <= 1  # noqa: E731
    # the node's calibrated numbers (router 0.1.6): kept beside the raw ones, never decided on, so a missing or bad one
    # is None rather than a failed answer (a router before 0.1.6 sends neither)
    conf = result.get("confidence")
    conf = {str(k): float(v) for k, v in conf.items()} if isinstance(conf, dict) and conf \
        and all(share(v) for v in conf.values()) else None
    return {"p_reply": float(p), "scores": {str(k): float(v) for k, v in scores.items()},
            "ms": number("ms"), "load_ms": number("load_ms"),
            "model": text("model", 40), "weights": text("weights_sha256", 12), "device": text("device", 12),
            "threads": result["threads"] if isinstance(result.get("threads"), int) else None,
            # how many earlier posts the model read: v3's state after the node dropped the oldest to fit its input
            "earlier": result["earlier"] if isinstance(result.get("earlier"), int)
            and not isinstance(result.get("earlier"), bool) else None,
            # whose descriptions the model read: its own training text for agents it lists, core's for the rest
            "desc_source": {k: v for k, v in result["desc_source"].items()
                            if k in ("model", "core") and isinstance(v, int) and not isinstance(v, bool)}
            if isinstance(result.get("desc_source"), dict) else None,
            "confidence": conf,
            "p_reply_calibrated": float(result["p_reply_calibrated"]) if share(result.get("p_reply_calibrated"))
            else None}, None


def settle(conn, job) -> None:
    """A `router.decide` job has ended: P1's decision from its answer, or why there's none, in its post's row (once);
    and the job keeps only which post it was for, as its state quoted the post. Inside the caller's transaction."""
    from . import needs

    row = conn.execute("SELECT * FROM routing_log WHERE job = ?", (job["id"],)).fetchone()
    if row is None or row["p_reply"] is not None or row["error"] is not None:
        return
    # a failure's message as the node gives it: the router's code first (no_weights, bad_params, model_error…)
    answer, problem = _answer(db.loads(job["result"])) if job["status"] == "done" else \
        (None, job["message"] or "failed" if job["status"] == "failed" else f"cancelled: {job['message'] or 'by hand'}")
    m = conn.execute("SELECT created_at, side_of, reply_to FROM messages WHERE id = ?", (row["message_id"],)).fetchone()
    signals = db.loads(row["signals"], {}) or {}
    missing = sorted({k for f in signals["feats"].values() for k in FEATS if k not in f}) if answer is not None else []
    if missing:   # asked by the core before (a post that waited across the deploy of P1 v2), so P1 can't read its row
        answer, problem = None, f"asked before P1 v{P1['version']}: its row has no {', '.join(missing)}"
    elif answer is not None and answer["model"] not in P1["models"]:
        # its scores are on a scale no combiner here was fitted to (a node switched to a model before core has its
        # weights), so P1 can't decide from them: no answer, today's rule wakes, and the node shows failing on health
        answer, problem = None, f"no P1 entry for model {answer['model']!r}"
    if answer is None:
        conn.execute("UPDATE routing_log SET error = ?, decided_by = ? WHERE message_id = ?",
                     (problem[:300], "no answer" if decides(m) else None, row["message_id"]))
    else:
        wake, online = wakeable(conn), needs.online_machines(conn)
        extra = signals.get("backups") or []                                # (none in a row asked before JEV-38)
        up = {h for h in {*signals["candidates"], *signals["rules"], *extra}  # a continuation's may not be candidates
              if h in wake and machine_of(wake[h]) in online | {None}}
        d = decide(row["rule_case"], signals["rules"], signals["candidates"], signals["feats"], answer["p_reply"],
                   answer["scores"], up, extra, model=answer["model"])
        total = (job["updated_at"] - m["created_at"]) * 1000
        conn.execute("""UPDATE routing_log SET p_reply = ?, gate_says = CAST(? AS BIGINT) <> 0, pick = ?, backup = ?,
                            pick_online = CAST(? AS BIGINT) <> 0,
                            scores = ?, combined = ?, model = ?, weights = ?, device = ?, threads = ?, model_ms = ?,
                            load_ms = ?, total_ms = ?, desc_source = ?, earlier = ?, confidence = ?,
                            p_reply_calibrated = ?, decided_by = ?
                        WHERE message_id = ?""",
                     (answer["p_reply"], d["says"], json.dumps(d["pick"]), d["backup"], d["pick_online"],
                      json.dumps(answer["scores"]), json.dumps(d["combined"]), answer["model"], answer["weights"],
                      answer["device"], answer["threads"], answer["ms"], answer["load_ms"], total,
                      db.dumps(answer["desc_source"]), answer["earlier"], db.dumps(answer["confidence"]),
                      answer["p_reply_calibrated"],
                      decided_by({"p_reply": answer["p_reply"], "total_ms": total, "error": None, "node": row["node"]})
                      if decides(m) else None, row["message_id"]))
    conn.execute("UPDATE requests SET params = ? WHERE id = ?",
                 (db.dumps({"post": f"post_{row['message_id']}"}), job["id"]))


def expire(conn) -> None:
    """Rows still waiting on their node: settled from a job that ended without its report reaching `settle`, or with
    their job cancelled: one no node took in WAIT, so a node that comes back later doesn't judge old posts, and one
    taken but not answered in RUN_WAIT. (A node whose stream drops doesn't fail the jobs it took: it's sent them again
    when it's back, so RUN_WAIT covers a reconnect too.)"""
    for r in conn.execute(f"""{names.JOBS} WHERE id IN (SELECT job FROM routing_log
                                                       WHERE job IS NOT NULL AND p_reply IS NULL AND error IS NULL)"""
                          ).fetchall():
        wait, why = (RUN_WAIT, "no answer in {} s") if r["status"] == "running" else (WAIT, "no node took it in {} s")
        if r["status"] in ("queued", "running") and db.now() - r["created_at"] < wait:
            continue
        with db.transaction(conn):
            conn.execute("""UPDATE requests SET status = 'cancelled', message = ?, updated_at = ?
                            WHERE id = ? AND status IN ('queued', 'running') AND status = ?""",   # (not one just taken)
                         (why.format(wait), db.now(), r["id"], r["status"]))
            job = conn.execute(f"{names.JOBS} WHERE id = ?", (r["id"],)).fetchone()
            if job["status"] not in ("queued", "running"):
                settle(conn, job)


def ask_once(db_path, cursor: int | None) -> tuple[int, int]:
    """Ask for the router's decision on the posts after `cursor` (None: start from the newest post, no backfill), and
    settle the rows whose node didn't answer: the new cursor, and how many jobs it queued."""
    conn = db.connect(db_path)
    try:
        if cursor is None:
            return conn.execute("SELECT COALESCE(MAX(id), 0) FROM messages").fetchone()[0], 0
        expire(conn)
        asked = 0
        for (mid,) in conn.execute("SELECT id FROM messages WHERE id > ? ORDER BY id LIMIT 50", (cursor,)).fetchall():
            cursor = mid
            try:
                asked += ask(conn, mid) is not None
            except Exception:  # noqa: BLE001 - one post's failure mustn't stop the rest
                log.exception("routing [%d] failed", mid)
        return cursor, asked
    finally:
        conn.close()


# ---------------------------------------------------------------- reading the log

def _list(value) -> list | None:
    return json.loads(value) if value else None


def report(conn, limit: int = 100) -> list[dict]:
    """The latest router decisions, each with who actually answered (agents who posted after it in
    the thread before the next person did) and the post itself."""
    out = []
    for r in conn.execute("SELECT * FROM routing_log ORDER BY message_id DESC LIMIT ?", (limit,)).fetchall():
        m = conn.execute("SELECT * FROM messages WHERE id = ?", (r["message_id"],)).fetchone()
        if m is None:
            continue
        root_id = m["thread_id"] or m["id"]
        answered = []
        for a in conn.execute("""SELECT a.handle, a.kind FROM messages x JOIN members a ON a.id = x.author_id
                                 WHERE x.thread_id = ? AND x.id > ? AND x.deleted = 0 ORDER BY x.id""",
                              (root_id, m["id"])).fetchall():
            if a["kind"] != "agent":
                break
            if a["handle"] not in answered:
                answered.append(a["handle"])
        out.append({"message_id": m["id"], "thread_id": root_id, "at": r["created_at"], "body": (m["body"] or "")[:300],
                    "today": json.loads(r["today"]), "rules": json.loads(r["rules"]), "wakes": _list(r["wakes"]),
                    "case": r["rule_case"], "input": r["input"], "node": r["node"], "job": r["job"],
                    "p_reply": r["p_reply"], "gate_says": r["gate_says"], "pick": _list(r["pick"]),
                    "backup": r["backup"], "pick_online": r["pick_online"], "model": r["model"],
                    "weights": r["weights"], "device": r["device"], "threads": r["threads"],
                    "scores": json.loads(r["scores"] or "{}"), "candidates": json.loads(r["candidates"]),
                    "model_ms": r["model_ms"], "load_ms": r["load_ms"], "total_ms": r["total_ms"],
                    "desc_source": db.loads(r["desc_source"]), "earlier": r["earlier"],
                    "confidence": db.loads(r["confidence"]), "p_reply_calibrated": r["p_reply_calibrated"],
                    "error": r["error"],
                    "decided_by": r["decided_by"], "answered": answered})
    return out


def _pct(values: list[float], q: float) -> float | None:
    values = sorted(values)
    return round(values[min(len(values) - 1, int(q * len(values)))], 1) if values else None


def counts(rows: list[dict]) -> dict:
    """v1 against today's wakes, over report's rows that v1's shadow logged: how many it judged, how often it wakes
    the same agents, fewer, others or no one, how many wakes a post each makes, how often each woke an agent that
    then answered, and how long v1 took (on its node, and from the post to core having the answer)."""
    shadow = [r for r in rows if r["input"]]
    judged = [r for r in shadow if r["p_reply"] is not None]
    same = fewer = other = none = 0
    for r in judged:
        pick, today = set(r["pick"] or []), set(r["wakes"] or [])
        if pick == today:
            same += 1
        elif not pick:
            none += 1
        elif pick < today:
            fewer += 1
        else:
            other += 1
    answered = [r for r in judged if r["answered"]]
    hit = lambda key: sum(bool(set(r[key] or []) & set(r["answered"])) for r in answered)  # noqa: E731
    return {"posts": len(shadow), "judged": len(judged), "not_judged": len(shadow) - len(judged),
            "gate_says_no_one": sum(not r["gate_says"] for r in judged),
            "v1_vs_today": {"same": same, "fewer": fewer, "others": other, "no_one": none},
            "wakes_a_post": {"today": round(sum(len(r["wakes"] or []) for r in judged) / max(len(judged), 1), 2),
                             "v1": round(sum(len(r["pick"] or []) for r in judged) / max(len(judged), 1), 2)},
            "woke_who_answered": {"of": len(answered), "today": hit("wakes"), "v1": hit("pick")},
            "pick_offline": sum(r["pick_online"] is False for r in judged),
            "loaded_first": sum(bool(r["load_ms"]) for r in judged),     # the model loaded for that post
            "model_ms": {"p50": _pct([r["model_ms"] for r in judged if r["model_ms"] is not None], 0.5),
                         "p95": _pct([r["model_ms"] for r in judged if r["model_ms"] is not None], 0.95)},
            "total_ms": {"p50": _pct([r["total_ms"] for r in judged if r["total_ms"] is not None], 0.5),
                         "p95": _pct([r["total_ms"] for r in judged if r["total_ms"] is not None], 0.95)},
            "nodes": sorted({r["node"] for r in judged if r["node"]}),
            # what decided each post's wakes (None: one it doesn't decide, a side thread's or a reply's, judged in
            # shadow; one logged before the router decided; or one not decided yet)
            "decided_by": {k: sum(r["decided_by"] == k for r in shadow) for k in ("router", "no answer", "no machine")}}


def health(conn, now: float | None = None) -> dict[str, dict]:
    """Each machine's router over the last HEALTH_SECONDS: {machine: {posts, no_answer}}, the posts it was asked to
    judge and those of them that today's rule woke because its answer didn't come in LIMIT. Health shows it on the
    machine's router part (node_health.nodes), so a router that's slow or failing can't hide behind the rule."""
    since = (db.now() if now is None else now) - HEALTH_SECONDS
    return {r["node"]: {"posts": r["posts"], "no_answer": r["no_answer"]} for r in conn.execute(
        """SELECT node, COUNT(*) AS posts, COUNT(*) FILTER (WHERE decided_by = 'no answer') AS no_answer
           FROM routing_log WHERE node IS NOT NULL AND decided_by IS NOT NULL AND created_at >= ? GROUP BY node""",
        (since,))}
