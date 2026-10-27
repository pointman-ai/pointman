"""Needs you records (docs/dev/needs-you.md; James, thread 7940 [7939], [9134]; MB-413): what waits on a person, each
reported by whoever knows, on OSC 7501's model. A record is replaced whole by each report and cleared with
everything under its id. Each source owns the ids under its own prefix: a node `<machine>/…` (its whole set each
time), core `core/…`, an agent `agents/<handle>/…`. Postgres only (pg.SCHEMA's needs_records, needs_seen and
needs_dismissed)."""

from __future__ import annotations

import json
import re

from . import db

SEGMENT = re.compile(r"[A-Za-z0-9_.+-]{1,32}")
APP = re.compile(r"[A-Za-z0-9_.+-]{1,32}")
HANDLE = re.compile(r"[a-z0-9][a-z0-9_-]{0,63}")
STATES = ("idle", "working", "done", "blocked", "error")
SHOWN = ("blocked", "error", "done")         # what Needs you shows (done until seen)
KINDS = ("permission", "question", "auth", "setup", "decision")
# a board id: OSC 7501's (128 bytes, 8 levels, which the node checks of a program's own id) under its source's
# prefix (`<machine>/terminals/<term>/id/`), so bounds of its own
MAX_ID, MAX_DEPTH = 256, 12
MAX_TITLE, MAX_MSG = 192, 2048
MAX_RECORDS = 256                             # an agent's
MAX_SET = 1024                                # a node's whole set: its terminals' (64 each) and the rest
RESERVED = ("core", "agents")                  # prefixes no machine can be: core's own and agents'
OFFLINE = 120                                 # a node not seen for this long is offline: its records are hidden
CONTROL = re.compile(r"[\x00-\x1f\x7f-\x9f]")
MARKS = ("needs_seen", "needs_dismissed")      # a person's marks on a record's versions: go when the record goes


# the machines whose nodes are on the stream now, bound to them (app.py sets it to Streams'), for who's online
streaming = lambda: set()  # noqa: E731


def text_ok(v) -> bool:
    """Text Postgres and JSON can carry: UTF-8 (no lone surrogate, which a JSON escape can make)."""
    try:
        v.encode("utf-8")
        return True
    except UnicodeEncodeError:
        return False


def safe(v: str) -> str:
    """Text to say back, whatever came in: a lone surrogate becomes "?"."""
    return v.encode("utf-8", "replace").decode("utf-8")


class Refused(Exception):
    def __init__(self, message: str, status: int = 400):
        super().__init__(message)
        self.message, self.status = message, status


def valid_id(rid) -> bool:
    if not isinstance(rid, str) or not rid or len(rid) > MAX_ID:
        return False
    parts = rid.split("/")
    # `.` and `..` would be lost from a record's URL (…/records/{id}/seen)
    return len(parts) <= MAX_DEPTH and all(SEGMENT.fullmatch(p) and p not in (".", "..") for p in parts)


def under(rid: str, prefix: str) -> bool:
    """Whether `rid` is `prefix` or one of its descendants."""
    return rid == prefix or rid.startswith(prefix + "/")


def clean(raw: dict, prefix: str, people: dict[str, int]) -> dict:
    """A record as a source sent it, checked: its id under `prefix`, the rest as docs/dev/needs-you.md has it.
    `people` maps the workspace's handles to member ids, for `for`."""
    if not isinstance(raw, dict):
        raise Refused("a record is an object")
    rid = raw.get("id")
    if not valid_id(rid) or not under(rid, prefix):
        raise Refused(f"id: segments of [A-Za-z0-9_.+-], at most {MAX_DEPTH} and {MAX_ID} characters, under {prefix}/")
    state = raw.get("state")
    if state not in STATES:
        raise Refused(f"{rid}: state is one of {', '.join(STATES)}")
    kind = raw.get("kind")
    if kind not in KINDS:
        kind = None             # a later node's kind reads as unset, and the record is kept (types.md's rule 4)
    elif state != "blocked":
        raise Refused(f"{rid}: kind ({', '.join(KINDS)}) goes with blocked only")
    app = raw.get("app")
    if app is not None and not (isinstance(app, str) and APP.fullmatch(app)):
        raise Refused(f"{rid}: app is [A-Za-z0-9_.+-], at most 32 characters")
    texts = {}
    for key, most in (("title", MAX_TITLE), ("msg", MAX_MSG)):
        v = raw.get(key)
        if v is not None and (not isinstance(v, str) or not text_ok(v) or len(v.encode()) > most or CONTROL.search(v)):
            raise Refused(f"{rid}: {key} is one line of at most {most} bytes, with no control characters")
        texts[key] = v
    progress = raw.get("progress")
    if progress is not None and (not isinstance(progress, int) or isinstance(progress, bool) or not 0 <= progress <= 100
                                 or state not in ("working", "blocked")):
        raise Refused(f"{rid}: progress is 0 to 100, with working or blocked")
    who = raw.get("for")
    if not isinstance(who, list) or not who or len(who) > 64 or not all(isinstance(h, str) and text_ok(h) for h in who):
        raise Refused(f"{rid}: for names the people it's for, by handle")
    members = []
    for h in who:
        h = h.removeprefix("@").lower()
        if h not in people:
            raise Refused(f"{rid}: for: @{h} isn't in this workspace")
        members.append(people[h])
    action = raw.get("action")
    if action is not None:
        action = clean_action(rid, action)
    return {"id": rid, "state": state, "kind": kind, "app": app, "title": texts["title"], "msg": texts["msg"],
            "progress": progress, "members": sorted(set(members)), "action": action}


def clean_action(rid: str, a) -> dict:
    """One button: open a link, or run a node command as the person who taps it (MB-276's mechanism)."""
    if not isinstance(a, dict) or not isinstance(a.get("label"), str) or not 0 < len(a["label"]) <= 40 \
            or not text_ok(a["label"]) or CONTROL.search(a["label"]):
        raise Refused(f"{rid}: action has a label of at most 40 characters, on one line")
    if set(a) == {"label", "open"} and isinstance(a["open"], str) and text_ok(a["open"]) \
            and re.fullmatch(r"(https|pointman)://[^\s\x00-\x1f\x7f-\x9f]{1,500}", a["open"]):
        return {"label": a["label"], "open": a["open"]}
    if set(a) <= {"label", "command", "machine", "params"} and isinstance(a.get("command"), str) \
            and re.fullmatch(r"[a-z][a-z0-9_.-]{0,63}", a["command"]) and isinstance(a.get("machine"), str) \
            and SEGMENT.fullmatch(a["machine"]) and isinstance(a.get("params", {}), dict) and params_ok(a.get("params", {})):
        return {"label": a["label"], "command": a["command"], "machine": a["machine"], "params": a.get("params", {})}
    raise Refused(f"{rid}: action opens an https:// or pointman:// link, or runs a command on a machine")


def params_ok(params: dict) -> bool:
    """A command's params: JSON of at most 4,096 bytes, in UTF-8."""
    try:
        return len(json.dumps(params, ensure_ascii=False).encode("utf-8")) <= 4096
    except (UnicodeEncodeError, TypeError, ValueError):
        return False


def people_of(conn, workspace_id: int) -> dict[str, int]:
    return {r["handle"]: r["id"] for r in conn.execute(
        """SELECT m.id, m.handle FROM members m JOIN workspace_members w ON w.member_id = m.id
           WHERE w.workspace_id = ? AND m.kind = 'human'""", (workspace_id,))}


def _members_of(conn, workspace_id: int, prefix: str) -> set[int]:
    out: set[int] = set()
    for r in conn.execute("SELECT members FROM needs_records WHERE workspace_id = ? AND (id = ? OR starts_with(id, ?))",
                          (workspace_id, prefix, prefix + "/")):
        out.update(json.loads(r["members"]))
    return out


def terminal_people(conn, workspace_id: int, machine: str) -> dict[str, str]:
    """The terminals open on this machine, each with the handle of the person who opened it."""
    return {f"term_{r['id']}": r["handle"] for r in conn.execute(
        """SELECT t.id, m.handle FROM terminals t JOIN members m ON m.id = t.member_id
           WHERE t.workspace_id = ? AND t.machine_id = (SELECT id FROM machines WHERE name = ?)
           AND t.closed_at IS NULL""", (workspace_id, machine))}


def agent_people(conn, workspace_id: int, handle: str) -> list[str]:
    """Who an agent's session waits on: the person who spawned it, else the workspace's owners."""
    row = conn.execute("""SELECT p.handle FROM members a JOIN members p ON p.id = a.spawned_by
                          WHERE a.handle = ? AND a.kind = 'agent' AND p.kind = 'human'""", (handle,)).fetchone()
    if row is not None:
        return [row["handle"]]
    return [r["handle"] for r in conn.execute(
        """SELECT m.handle FROM workspace_members w JOIN members m ON m.id = w.member_id
           WHERE w.workspace_id = ? AND w.role = 'owner' AND m.kind = 'human' ORDER BY w.joined_at, m.id""",
        (workspace_id,))]


def machine_person(conn, machine: str) -> list[str]:
    """Whose a node's own checks are: the machine's person, as its settings are (person_config.owner_of: who
    approved its key, else its workspace's owner)."""
    from . import person_config

    member = person_config.owner_of(conn, machine)
    row = conn.execute("SELECT handle FROM members WHERE id = ?", (member,)).fetchone() if member else None
    return [row["handle"]] if row else []


def fill_for(conn, workspace_id: int, machine: str, raws: list) -> list:
    """Who a node's records are for, where core knows better than the node: a terminal's
    (`<machine>/terminals/<term>/…`) are for whoever opened it, and one for a terminal core has closed is gone
    already; an agent's session's (`<machine>/sessions/<handle>/…`) are for its person; the node's own checks
    (`<machine>/health/…`, like fseventsd's memory) are the machine's person's unless they name theirs. Others
    say their own."""
    if not isinstance(raws, list):
        return raws
    opened = checks = None
    out = []
    for raw in raws:
        parts = raw.get("id").split("/") if isinstance(raw, dict) and isinstance(raw.get("id"), str) else []
        if len(parts) >= 3 and parts[:2] == [machine, "terminals"]:
            opened = terminal_people(conn, workspace_id, machine) if opened is None else opened
            if parts[2] not in opened:
                continue
            raw = {**raw, "for": [opened[parts[2]]]}
        elif len(parts) >= 3 and parts[:2] == [machine, "sessions"]:
            raw = {**raw, "for": agent_people(conn, workspace_id, parts[2])}
        elif len(parts) >= 3 and parts[:2] == [machine, "health"] and not raw.get("for"):
            checks = machine_person(conn, machine) if checks is None else checks
            if checks:
                raw = {**raw, "for": checks}
        out.append(raw)
    return out


def replace_set(conn, workspace_id: int, prefix: str, raws: list, source: str) -> tuple[set[int], list[dict]]:
    """A source's whole set under `prefix` (a node's, from its shells, its agents' hooks and its checks): what
    it sends is kept, what it doesn't is gone. A record that isn't right is left out, and said why, so one
    source's mistake doesn't take the others' records with it. The people whose records changed, and what
    was refused."""
    if not isinstance(raws, list) or len(raws) > MAX_SET:
        raise Refused(f"records: a list of at most {MAX_SET}")
    people = people_of(conn, workspace_id)
    records, refused = [], []
    for raw in raws:
        try:
            r = clean(raw, prefix, people)
        except Refused as e:
            rid = raw.get("id") if isinstance(raw, dict) and isinstance(raw.get("id"), str) else None
            refused.append({"id": safe(rid[:MAX_ID]) if rid else None, "why": safe(e.message)})
            continue
        if any(r["id"] == k["id"] for k in records):
            refused.append({"id": r["id"], "why": "each id once: the first is kept"})
            continue
        records.append(r)
    kept = {r["id"]: r for r in conn.execute(
        "SELECT * FROM needs_records WHERE workspace_id = ? AND (id = ? OR starts_with(id, ?))", (workspace_id, prefix, prefix + "/"))}
    touched: set[int] = set()
    now = db.now()
    sent = {r["id"] for r in records}
    for rid, old in kept.items():
        if rid not in sent:
            touched.update(json.loads(old["members"]))
    if set(kept) - sent:
        gone = list(set(kept) - sent)
        conn.execute("DELETE FROM needs_records WHERE workspace_id = ? AND id = ANY(?)", (workspace_id, gone))
        for table in MARKS:
            conn.execute(f"DELETE FROM {table} WHERE workspace_id = ? AND id = ANY(?)", (workspace_id, gone))
    for r in records:
        old = kept.get(r["id"])
        row = (r["state"], r["kind"], r["app"], r["title"], r["msg"], r["progress"], json.dumps(r["members"]),
               json.dumps(r["action"]) if r["action"] else None)
        if old is not None and (old["state"], old["kind"], old["app"], old["title"], old["msg"], old["progress"],
                                old["members"], old["action"]) == row:
            continue                       # unchanged: its version stays, so a seen or dismissed one stays so
        touched.update(r["members"])
        if old is not None:
            touched.update(json.loads(old["members"]))
        _write(conn, workspace_id, r["id"], source, row, now)
    return touched, refused


def _write(conn, workspace_id: int, rid: str, source: str, row: tuple, now: float) -> None:
    """A record, new or changed, at a version no record has had."""
    conn.execute("""INSERT INTO needs_records (workspace_id, id, source, state, kind, app, title, msg, progress,
                                               members, action, version, updated_at)
                    VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, nextval('needs_versions'), ?)
                    ON CONFLICT (workspace_id, id) DO UPDATE SET source = excluded.source, state = excluded.state,
                        kind = excluded.kind, app = excluded.app, title = excluded.title, msg = excluded.msg,
                        progress = excluded.progress, members = excluded.members, action = excluded.action,
                        version = excluded.version, updated_at = excluded.updated_at""",
                 (workspace_id, rid, source, *row, now))


def take_rev(conn, workspace_id: int, prefix: str, incarnation: int, rev: int) -> dict | None:
    """Whether a source's set is newer than the last it sent, by (incarnation, rev): the node process (when it
    started) and its count of sets. An older one (a request that came late, or a process a newer one replaced)
    is ignored, so it can't bring back what a newer one cleared; a restarted node counts from 1 again. None when
    it's taken, else the last one's (incarnation, rev)."""
    row = conn.execute("SELECT incarnation, rev FROM needs_sources WHERE workspace_id = ? AND prefix = ?",
                       (workspace_id, prefix)).fetchone()
    if row is not None and (incarnation, rev) <= (row["incarnation"], row["rev"]):
        return {"incarnation": row["incarnation"], "rev": row["rev"]}
    conn.execute("""INSERT INTO needs_sources (workspace_id, prefix, incarnation, rev, updated_at) VALUES (?, ?, ?, ?, ?)
                    ON CONFLICT (workspace_id, prefix) DO UPDATE SET incarnation = excluded.incarnation,
                        rev = excluded.rev, updated_at = excluded.updated_at""",
                 (workspace_id, prefix, incarnation, rev, db.now()))
    return None


def put_one(conn, workspace_id: int, prefix: str, raw: dict, source: str) -> set[int]:
    """One record, replaced whole (an agent's `raise_need_record`). The people it changed things for."""
    people = people_of(conn, workspace_id)
    r = clean(raw, prefix, people)
    if conn.execute("SELECT COUNT(*) FROM needs_records WHERE workspace_id = ? AND starts_with(id, ?) AND id <> ?",
                    (workspace_id, prefix + "/", r["id"])).fetchone()[0] >= MAX_RECORDS:
        raise Refused(f"at most {MAX_RECORDS} records: clear some first", 409)
    before = _members_of(conn, workspace_id, r["id"])
    old = conn.execute("SELECT * FROM needs_records WHERE workspace_id = ? AND id = ?", (workspace_id, r["id"])).fetchone()
    row = (r["state"], r["kind"], r["app"], r["title"], r["msg"], r["progress"], json.dumps(r["members"]),
           json.dumps(r["action"]) if r["action"] else None)
    if old is not None and (old["state"], old["kind"], old["app"], old["title"], old["msg"], old["progress"],
                            old["members"], old["action"]) == row:
        return set()
    _write(conn, workspace_id, r["id"], source, row, db.now())
    return before | set(r["members"])


def clear(conn, workspace_id: int, rid: str, prefix: str) -> set[int]:
    """A record and everything under its id, within the source's own prefix. The people it was for."""
    if not valid_id(rid) or not under(rid, prefix):
        raise Refused(f"id: one of yours, under {prefix}/")
    members = _members_of(conn, workspace_id, rid)
    for table in ("needs_records", *MARKS):
        conn.execute(f"DELETE FROM {table} WHERE workspace_id = ? AND (id = ? OR starts_with(id, ?))",
                     (workspace_id, rid, rid + "/"))
    return members


def online_machines(conn) -> set[str]:
    """Machines whose node is there: on the stream, or heard over HTTP (a heartbeat, or a report of its records)
    in the last OFFLINE seconds. By the machine its node's token is bound to (node_binding), never the token's
    own name; a machine with none of these isn't online."""
    since = db.now() - OFFLINE
    out = set(streaming())
    out.update(r[0] for r in conn.execute("""SELECT mc.name FROM node_machines n JOIN machines mc ON mc.id = n.machine_id
                                            JOIN tokens t ON t.id = n.token_id JOIN agents a ON a.name = t.name
                                            WHERE a.last_seen > ?""", (since,)))
    out.update(r[0] for r in conn.execute("SELECT prefix FROM needs_sources WHERE updated_at > ?", (since,)))
    return out


TERMINAL_RECORD = re.compile(r"([^/]+)/terminals/term_(\d{1,18})(/.*)?")


def for_member(conn, member_id: int, workspace_id: int) -> list[dict]:
    """What waits on this person, newest first: blocked and error records, and done ones they haven't seen at
    this version, but none they've dismissed at it. Hidden while they're stale, until the node's next set says
    what's still so: an offline node's, and a terminal's that core has closed (its Open would lead nowhere)."""
    seen, dismissed = ({r["id"]: r["version"] for r in conn.execute(
        f"SELECT id, version FROM {table} WHERE member_id = ? AND workspace_id = ?", (member_id, workspace_id))}
        for table in MARKS)
    online = None
    open_terminals = None
    out = []
    for r in conn.execute(f"""SELECT * FROM needs_records WHERE workspace_id = ? AND state IN ({','.join('?' * len(SHOWN))})
                              ORDER BY updated_at DESC, id""", (workspace_id, *SHOWN)):
        if member_id not in json.loads(r["members"]):
            continue
        if r["state"] == "done" and seen.get(r["id"], 0) >= r["version"]:
            continue
        if dismissed.get(r["id"], 0) >= r["version"]:          # whatever its state (MB-616)
            continue
        if r["source"].startswith("node:"):
            online = online_machines(conn) if online is None else online
            if r["source"][5:] not in online:
                continue
            m = TERMINAL_RECORD.fullmatch(r["id"])
            if m:
                if open_terminals is None:
                    open_terminals = {(t["machine"], t["id"]) for t in conn.execute(
                        """SELECT mc.name AS machine, t.id FROM terminals t JOIN machines mc ON mc.id = t.machine_id
                           WHERE t.workspace_id = ? AND t.closed_at IS NULL""", (workspace_id,))}
                if (m.group(1), int(m.group(2))) not in open_terminals:
                    continue
        out.append(dict(r))
    return out


def mark_seen(conn, member_id: int, workspace_id: int, rid: str, version: int) -> bool:
    """This person has seen this version of a record: a done one leaves their Needs you until it changes. False
    for a record that isn't theirs; Refused for a version it hasn't had."""
    return _mark(conn, "needs_seen", member_id, workspace_id, rid, version)


def dismiss(conn, member_id: int, workspace_id: int, rid: str, version: int) -> bool:
    """This person has dismissed this version of a record, whatever its state (MB-616): it leaves their Needs you
    until it changes. False for a record that isn't theirs; Refused for a version it hasn't had."""
    return _mark(conn, "needs_dismissed", member_id, workspace_id, rid, version)


def _mark(conn, table: str, member_id: int, workspace_id: int, rid: str, version: int) -> bool:
    """A person's mark on a version of a record of theirs; a late one for an older version never lowers it."""
    row = conn.execute("SELECT members, version FROM needs_records WHERE workspace_id = ? AND id = ?",
                       (workspace_id, rid)).fetchone()
    if row is None or member_id not in json.loads(row["members"]):
        return False
    if not 1 <= version <= row["version"]:
        raise Refused(f"version: at most {row['version']}, the one you were shown", 409)
    conn.execute(f"""INSERT INTO {table} (member_id, workspace_id, id, version, at) VALUES (?, ?, ?, ?, ?)
                     ON CONFLICT (member_id, workspace_id, id) DO UPDATE
                     SET version = GREATEST({table}.version, excluded.version), at = excluded.at""",
                 (member_id, workspace_id, rid, version, db.now()))
    return True


def fingerprint(conn, member_id: int, workspace_id: int) -> tuple[str, int]:
    """For needs_you_status: what this person's records look like now, and how many show."""
    rows = for_member(conn, member_id, workspace_id)
    return ",".join(f"R{r['id']}@{r['version']}" for r in rows), len(rows)
