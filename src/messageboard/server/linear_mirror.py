"""Linear leading a project, the board holding its copy (patchbay, thread 2065; the map is
extensions/linear/tracker.toml). Spark is the first:

    [team.spark]                     # the workspace file
    led_by = "linear"
    linear = { team = "ALA" }

    [project]                        # Spark's project file
    key = "ALA"
    team = "spark"
    [project.linear]
    mode = "lead"
    project = "Spark"                # the Linear project whose issues the board copies

Core reads Linear with James's personal API key (MB_LINEAR_API_KEY, from the vault; [2138]), so
everything it writes shows in Linear as him, and agents can't be Linear's delegate: the board keeps who
does the work.

- **In** (`pull`, every pass): issues updated since the last pass (the last 90 days the first time).
  Each becomes an item with Linear's identifier as its ref (ALA-1893): an epic when it has the EPIC
  label or an epic title ([EPIC], EPIC:, Epic N —), else a task (bug or feature by label); its state by
  the map (the Linear name kept in x.linear.state), parent, title, description, priority, estimate,
  due date, owner (by identity), labels, cycle (a sprint of the project's team, matched by dates) and
  project milestone. Linear leads: a field Linear changed overwrites the board's, and a state Linear
  changed is a move logged as `mirror.moved`.
- **Out** (`push`, on the board's changes): what the board changed and Linear didn't goes to Linear
  (issueUpdate), and a task made on the board becomes a Linear issue, whose identifier becomes the
  item's ref. The next pull confirms it, and a write Linear refused is overwritten by what Linear has.
"""

from __future__ import annotations

import logging
import threading
import re
import tomllib
from datetime import datetime, timedelta, timezone

import httpx

from ..env import env
from . import db, mirrors, projects, registry

log = logging.getLogger(__name__)
_pass = threading.Lock()                           # one pass at a time: two would both write

TOOL = "linear"
API = "https://api.linear.app/graphql"
FIRST_DAYS = 90
POLL_SECONDS = 60                                  # a pull at most once a minute (Linear's rate limits)
PAGES = 10                                         # 1,000 issues a pass at most
KIND_LABELS = {"bug": "bug", "feature": "feature"}   # Linear's default labels, compared ignoring case

class SyncError(Exception):
    pass


def api_key() -> str | None:
    return env("LINEAR_API_KEY")


def http() -> httpx.Client:
    return httpx.Client(timeout=30)


def gql(query: str, variables: dict | None = None) -> dict:
    key = api_key()
    if not key:
        raise SyncError("no Linear API key (MB_LINEAR_API_KEY)")
    with http() as h:
        r = h.post(API, json={"query": query, "variables": variables or {}},
                   headers={"Authorization": key, "Content-Type": "application/json"})
    if r.status_code != 200:
        raise SyncError(f"Linear answered {r.status_code}: {r.text[:200]}")
    out = r.json()
    if out.get("errors"):
        raise SyncError("Linear: " + "; ".join(e.get("message", "?") for e in out["errors"])[:300])
    return out["data"]


# ---------------------------------------------------------------- the map (extensions/linear/tracker.toml)


_MAP: dict | None = None


def tracker() -> dict:
    global _MAP
    if _MAP is None:
        folder = registry.folder()
        path = folder / "linear" / "tracker.toml" if folder else None
        if path is None or not path.exists():
            raise SyncError("extensions/linear/tracker.toml isn't where core runs")
        _MAP = tomllib.loads(path.read_text())
    return _MAP


def import_state(state_type: str, state_name: str) -> dict:
    """A Linear workflow state as {category, held, outcome}: the first rule that matches."""
    for rule in tracker()["issue"]["import"]:
        if rule.get("type") != state_type:
            continue
        if "name" in rule and not re.search(rule["name"], state_name or ""):
            continue
        return {"category": rule["category"], "held": bool(rule.get("held")), "outcome": rule.get("outcome")}
    return {"category": "backlog", "held": False, "outcome": None}


def export_state(states: list[dict], category: str, held: bool) -> dict | None:
    """The team's state for (category, held), by the map's export lists."""
    rules = tracker()["issue"]["export"]
    for choice in rules["held"] if held and category == "active" else rules[category]:
        if "label" in choice:
            continue
        for s in states:
            if choice.get("type") != s["type"]:
                continue
            if "name" in choice and not re.search(choice["name"], s["name"]):
                continue
            if "not_name" in choice and re.search(choice["not_name"], s["name"]):
                continue
            return s
    return None


def is_epic(issue: dict) -> bool:
    rule = tracker()["epic"]
    labels = {lb["name"].lower() for lb in (issue.get("labels") or {}).get("nodes") or []}
    return bool(labels & {lb.lower() for lb in rule["labels"]}) or any(
        re.search(t, issue.get("title") or "") for t in rule["titles"])


def kind_of(issue: dict) -> str:
    labels = {lb["name"].lower() for lb in (issue.get("labels") or {}).get("nodes") or []}
    return next((k for k, lb in KIND_LABELS.items() if lb in labels), "task")


PRIORITY_IN = {0: None, 1: "urgent", 2: "high", 3: "normal", 4: "low"}
PRIORITY_OUT = {v: k for k, v in PRIORITY_IN.items() if v}


# ---------------------------------------------------------------- Linear's side, as the board sees it


ISSUE_FIELDS = """id identifier title description priority estimate dueDate url updatedAt
  state { id name type } assignee { id name email } labels { nodes { id name } }
  parent { id identifier } project { id name } projectMilestone { id name targetDate }
  cycle { id number name startsAt endsAt }"""


def remote(issue: dict) -> dict:
    """A Linear issue as the fields the board compares (what `sent` holds for Linear)."""
    epic_labels = {lb.lower() for lb in tracker()["epic"]["labels"]}
    labels = sorted(lb["name"] for lb in (issue.get("labels") or {}).get("nodes") or []
                    if lb["name"].lower() not in epic_labels and lb["name"].lower() not in KIND_LABELS.values())
    st = issue.get("state") or {}
    mapped = import_state(st.get("type") or "", st.get("name") or "")
    estimate = issue.get("estimate")
    if why := projects.estimate_problem(estimate):         # left out, so the board's copy has none (and sends none)
        log.warning("linear: %s's estimate %.40r left out: %s", issue.get("identifier"), estimate, why)
        estimate = None
    return {"title": issue.get("title") or "", "body": issue.get("description") or "",
            "priority": PRIORITY_IN.get(issue.get("priority") or 0), "estimate": estimate,
            "target": issue.get("dueDate"), "labels": labels,
            "assignee": (issue.get("assignee") or {}).get("id"),
            "parent": (issue.get("parent") or {}).get("id"),
            "cycle": (issue.get("cycle") or {}).get("id"),
            "milestone": (issue.get("projectMilestone") or {}).get("id"),
            "state": st.get("name"), "category": mapped["category"], "held": mapped["held"]}


# ---------------------------------------------------------------- which projects Linear leads


def led_projects(conn) -> list[dict]:
    out = []
    for r in conn.execute("""SELECT pm.project_id, pm.spec, i.workspace_id, i.team, i.ref FROM project_mirrors pm
                             JOIN items i ON i.id = pm.project_id WHERE pm.tool = ?""", (TOOL,)):
        spec = db.loads(r["spec"], {}) or {}
        if (spec.get("mode") or "lead") != "lead":
            continue
        team = mirrors.team_spec(conn, r["workspace_id"], r["team"])
        team_key = spec.get("team") or ((team.get("mirrors") or {}).get(TOOL) or team.get(TOOL) or {}).get("team")
        if not team_key:
            continue
        out.append({"project_id": r["project_id"], "workspace_id": r["workspace_id"], "team": r["team"],
                    "key": r["ref"], "team_key": team_key, "linear_project": spec.get("project")})
    return out


def team_info(team_key: str, cache: dict) -> dict:
    if team_key not in cache:
        data = gql("""query($key: String!) { teams(filter: {key: {eq: $key}}) { nodes {
                        id key states { nodes { id name type } } labels(first: 250) { nodes { id name } }
                        cycles(first: 50, filter: {endsAt: {gt: "-P60D"}}) { nodes { id number name startsAt endsAt } }
                      } } viewer { id name }
                      issueLabels(first: 250, filter: {team: {null: true}}) { nodes { id name } } }""",
                   {"key": team_key})
        nodes = data["teams"]["nodes"]
        if not nodes:
            raise SyncError(f"no Linear team {team_key}")
        t = nodes[0]
        cache[team_key] = {"id": t["id"], "states": t["states"]["nodes"],
                           "labels": {lb["name"].lower(): lb["id"] for lb in
                                      data["issueLabels"]["nodes"] + t["labels"]["nodes"]},
                           "cycles": t["cycles"]["nodes"], "viewer": data["viewer"]}
    return cache[team_key]


def project_id_of(name: str | None, cache: dict) -> str | None:
    if not name:
        return None
    if ("project", name) not in cache:
        found = gql("""query($name: String!) { projects(filter: {name: {eq: $name}}) { nodes { id name } } }""",
                    {"name": name})["projects"]["nodes"]
        cache[("project", name)] = found[0]["id"] if found else None
    return cache[("project", name)]


# ---------------------------------------------------------------- in: Linear → board


def _sprint(conn, ws: int, team: str | None, cycle: dict | None) -> int | None:
    """The team's sprint with the cycle's dates, made if there's none (named as Linear names it)."""
    if not cycle or not team:
        return None
    start, end = cycle["startsAt"][:10], cycle["endsAt"][:10]
    if why := projects.sprint_dates_problem(start, end):
        log.warning("linear: cycle %s left out: %s", cycle.get("number"), why)
        return None
    row = conn.execute("SELECT id FROM sprints WHERE workspace_id = ? AND team = ? AND start = ?",
                       (ws, team, start)).fetchone()
    if row:
        return row["id"]
    name = cycle.get("name") or f"Cycle {cycle['number']}"
    return conn.execute("""INSERT INTO sprints (workspace_id, team, name, start, finish, created_at)
                           VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT (workspace_id, team, name) DO UPDATE SET
                           start = excluded.start, finish = excluded.finish RETURNING id""",
                        (ws, team, name, start, end, db.now())).fetchone()[0]


def _milestone(conn, ws: int, project_id: int, m: dict | None) -> int | None:
    if not m:
        return None
    slug = re.sub(r"[^a-z0-9]+", "-", m["name"].lower()).strip("-")[:40] or "milestone"
    row = conn.execute("SELECT id FROM milestones WHERE project_id = ? AND slug = ?", (project_id, slug)).fetchone()
    if row:
        return row["id"]
    return conn.execute("""INSERT INTO milestones (workspace_id, project_id, slug, title, target, created_at)
                           VALUES (?, ?, ?, ?, ?, ?) RETURNING id""",
                        (ws, project_id, slug, m["name"], (m.get("targetDate") or None), db.now())).fetchone()[0]


def _board_state(conn, ws: int, kind_name: str, linear_state: str, category: str) -> str:
    """The kind's state with Linear's name if it has one in the same category, else the category's first."""
    k = projects.kind(conn, ws, kind_name)
    for s in k["states"]:
        if s["name"].lower() == (linear_state or "").lower() and s["category"] == category:
            return s["name"]
    return projects.state_for(k, category)["name"]


def upsert(conn, proj: dict, issue: dict) -> str | None:
    """One Linear issue onto the board, inside the caller's transaction. Returns what it did. An issue let go (its
    item moved to another project, MB-625) is left alone."""
    ws = proj["workspace_id"]
    if conn.execute("SELECT 1 FROM mirror_released WHERE tool = ? AND remote_id = ?", (TOOL, issue["id"])).fetchone():
        return None
    have = mirrors.item_for(conn, TOOL, issue["id"])
    r = remote(issue)
    level = "epic" if is_epic(issue) else "task"
    kind = level if level == "epic" else kind_of(issue)
    parent_item = None
    if issue.get("parent"):
        p = mirrors.item_for(conn, TOOL, issue["parent"]["id"])
        parent_item = projects.item(conn, ws, p["item_id"]) if p else None
    if parent_item is not None and parent_item["level"] not in projects.PARENTS[level]:
        parent_item = None
    parent_id = parent_item["id"] if parent_item else proj["project_id"]
    owner = mirrors.member_for(conn, ws, TOOL, r["assignee"])
    fields = {"title": r["title"][:300] or issue["identifier"], "body": r["body"] or None, "priority": r["priority"],
              "estimate": r["estimate"], "target": r["target"], "labels": r["labels"] or None, "owner_id": owner,
              "sprint_id": _sprint(conn, ws, proj["team"], issue.get("cycle")),
              "milestone_id": _milestone(conn, ws, proj["project_id"], issue.get("projectMilestone"))}
    st = issue.get("state") or {}
    mapped = import_state(st.get("type") or "", st.get("name") or "")
    if have is None:
        try:
            # named in a project file already; a ref a moved item had isn't it (MB-625)
            it = projects.item(conn, ws, issue["identifier"], past=False)
        except LookupError:
            it = None
        if it is None:
            iid = projects.create(conn, ws, None, level=level, title=fields.pop("title"), kind_name=kind,
                                  ref=issue["identifier"], parent_id=parent_id,
                                  state=_board_state(conn, ws, kind, st.get("name"), mapped["category"]),
                                  links=[issue["url"]] if issue.get("url") else [],
                                  **{k: v for k, v in fields.items() if v is not None},
                                  extra={"linear": {"state": st.get("name")}})
            it = projects.item(conn, ws, iid)
            did = f"made {it['ref']}"
        else:
            projects.update(conn, it, None, {**fields, "parent_id": parent_id})
            did = f"linked {it['ref']}"
        mirrors.link(conn, it, TOOL, issue["id"], key=issue["identifier"], url=issue.get("url"), sent=r,
                     remote_updated=issue.get("updatedAt"))
    else:
        it = projects.item(conn, ws, have["item_id"])
        sent = have["sent"]
        changes = {}
        for f, col in (("title", "title"), ("body", "body"), ("priority", "priority"), ("estimate", "estimate"),
                       ("target", "target"), ("labels", "labels")):
            if r[f] != sent.get(f):
                changes[col] = fields[col] if col in fields else (r[f] or None)
        if r["assignee"] != sent.get("assignee"):
            changes["owner_id"] = owner
        if r["cycle"] != sent.get("cycle"):
            changes["sprint_id"] = fields["sprint_id"]
        if r["milestone"] != sent.get("milestone"):
            changes["milestone_id"] = fields["milestone_id"]
        if r["parent"] != sent.get("parent") and parent_id != it.get("parent_id"):
            changes["parent_id"] = parent_id
        extra = db.loads(it.get("extra"), {}) or {}
        if (extra.get("linear") or {}).get("state") != st.get("name"):
            changes["extra"] = {**extra, "linear": {**(extra.get("linear") or {}), "state": st.get("name")}}
        if changes:
            projects.update(conn, it, None, changes)
        did = "updated" if changes else None
        if (r["state"], r["category"]) != (sent.get("state"), sent.get("category")):
            it = projects.item(conn, ws, it["id"])
            to = _board_state(conn, ws, it["kind"], st.get("name"), mapped["category"])
            if to != it["state"]:
                # no after_move: Linear's own automations decide whether a parent closes (Spark keeps
                # epics open on purpose, [1586])
                projects.move(conn, it, to, None, reason=f"Moved to {st.get('name')} in Linear",
                              evidence={"event": "mirror.moved", "url": issue.get("url"), "tool": TOOL},
                              outcome=mapped["outcome"])
                did = f"moved to {to}"
        mirrors.remember(conn, it["id"], TOOL, r, issue.get("updatedAt"))
    now = projects.item(conn, ws, it["id"])
    if mapped["held"] != bool(now.get("held")) and (have is None or r["held"] != have["sent"].get("held")):
        projects.update(conn, now, None, {"held": f"{st.get('name')} in Linear" if mapped["held"] else None})
    return did


def _cursor(conn, project_id: int) -> str | None:
    row = conn.execute("SELECT cursor FROM mirror_polls WHERE project_id = ? AND tool = ?",
                       (project_id, TOOL)).fetchone()
    return row["cursor"] if row else None


def _set_cursor(conn, project_id: int, cursor: str | None, error: str | None = None) -> None:
    conn.execute("""INSERT INTO mirror_polls (project_id, tool, cursor, at, error) VALUES (?, ?, ?, ?, ?)
                    ON CONFLICT (project_id, tool) DO UPDATE SET cursor = COALESCE(excluded.cursor, mirror_polls.cursor),
                    at = excluded.at, error = excluded.error""", (project_id, TOOL, cursor, db.now(), error))


def pull(conn, proj: dict, cache: dict) -> int:
    """Issues Linear changed since the last pull, onto the board. Parents first. Returns how many."""
    since = _cursor(conn, proj["project_id"]) or (
        datetime.now(timezone.utc) - timedelta(days=FIRST_DAYS)).strftime("%Y-%m-%dT%H:%M:%S.000Z")
    filt: dict = {"team": {"key": {"eq": proj["team_key"]}}, "updatedAt": {"gt": since}}
    if proj.get("linear_project"):
        filt["project"] = {"name": {"eq": proj["linear_project"]}}
    issues, after = [], None
    for _ in range(PAGES):
        page = gql(f"""query($filter: IssueFilter, $after: String) {{
                         issues(filter: $filter, first: 100, after: $after) {{
                           nodes {{ {ISSUE_FIELDS} }} pageInfo {{ hasNextPage endCursor }} }} }}""",
                   {"filter": filt, "after": after})["issues"]
        issues += page["nodes"]
        if not page["pageInfo"]["hasNextPage"]:
            break
        after = page["pageInfo"]["endCursor"]
    by_id = {i["id"]: i for i in issues}

    def depth(i: dict) -> int:
        d, seen = 0, set()
        while i.get("parent") and i["parent"]["id"] in by_id and i["id"] not in seen:
            seen.add(i["id"])
            i, d = by_id[i["parent"]["id"]], d + 1
        return d

    n = 0
    newest = since
    for issue in sorted(issues, key=lambda i: (depth(i), i["updatedAt"])):
        try:
            with db.transaction(conn):
                if upsert(conn, proj, issue):
                    n += 1
        except (projects.ProjectError, LookupError) as e:
            log.warning("linear mirror: %s: %s", issue.get("identifier"), e)
        newest = max(newest, issue["updatedAt"])
    with db.transaction(conn):
        _set_cursor(conn, proj["project_id"], newest)
    return n


# ---------------------------------------------------------------- out: board → Linear


def wanted(conn, it: dict, info: dict, sent: dict | None = None) -> dict:
    """The fields of `remote()` as the board has the item. Where the board can't say (an assignee with
    no identity here, a parent issue the board never copied), Linear's stays."""
    sent = sent or {}
    labels = sorted(db.loads(it.get("labels"), []) or [])
    parent = mirrors.link_of(conn, it["parent_id"], TOOL) if it.get("parent_id") else None
    cycle = None
    if it.get("sprint_id"):
        s = conn.execute("SELECT start FROM sprints WHERE id = ?", (it["sprint_id"],)).fetchone()
        cycle = next((c["id"] for c in info["cycles"] if s and c["startsAt"][:10] == s["start"]), None)
    assignee = None
    if it.get("owner_id"):
        assignee = mirrors.remote_for(conn, it["workspace_id"], TOOL, it["owner_id"])
        if assignee is None and conn.execute("SELECT kind FROM members WHERE id = ?",
                                             (it["owner_id"],)).fetchone()["kind"] == "agent":
            assignee = info["viewer"]["id"]          # an agent's work is assigned to its person, the key's owner
    elif sent.get("assignee") and mirrors.member_for(conn, it["workspace_id"], TOOL, sent["assignee"]) is None:
        assignee = sent["assignee"]                  # someone the board doesn't know: theirs to keep
    parent_id = parent["remote_id"] if parent else None
    if parent is None and sent.get("parent") and mirrors.item_for(conn, TOOL, sent["parent"]) is None:
        parent_id = sent["parent"]                   # a parent older than the board's copy
    return {"title": it["title"], "body": it.get("body") or "", "priority": it.get("priority"),
            "estimate": it.get("estimate"), "target": it.get("target"), "labels": labels, "assignee": assignee,
            "parent": parent_id, "cycle": cycle, "category": it["category"], "held": bool(it.get("held")),
            "level": it["level"], "kind": it["kind"]}


def _input(want: dict, sent: dict, info: dict, *, new: bool) -> dict:
    out: dict = {}
    if new or want["title"] != sent.get("title"):
        out["title"] = want["title"]
    if new or want["body"] != sent.get("body"):
        out["description"] = want["body"]
    if want["priority"] != sent.get("priority"):
        out["priority"] = PRIORITY_OUT.get(want["priority"], 0)
    if want["estimate"] != sent.get("estimate"):
        out["estimate"] = want["estimate"]
    if want["target"] != sent.get("target"):
        out["dueDate"] = want["target"]
    if want["assignee"] != sent.get("assignee") and (want["assignee"] or not new):
        out["assigneeId"] = want["assignee"]
    if want["parent"] != sent.get("parent") and (want["parent"] or not new):
        out["parentId"] = want["parent"]
    if want["cycle"] != sent.get("cycle") and want["cycle"]:
        out["cycleId"] = want["cycle"]
    if new or want["labels"] != sent.get("labels"):
        names = {lb.lower() for lb in want["labels"]}
        if want["kind"] in KIND_LABELS:              # the kind and the epic mark are labels in Linear too
            names.add(KIND_LABELS[want["kind"]])
        if want["level"] == "epic":
            names.add(tracker()["epic"]["new"]["label"].lower())
        keep = sorted(i for n, i in info["labels"].items() if n in names)
        if keep or not new:
            out["labelIds"] = keep                   # labels Linear doesn't have stay on the board only
    if new or (want["category"], want["held"]) != (sent.get("category"), sent.get("held")):
        s = export_state(info["states"], want["category"], want["held"])
        if s is None and want["held"]:             # no hold state: the category's, and the hold label if there's one
            s = export_state(info["states"], want["category"], False)
            hold = next((i for n, i in info["labels"].items() if n == "on hold"), None)
            if hold:
                out["labelIds"] = sorted({*out.get("labelIds", [i for n, i in info["labels"].items()
                                                                 if n in {lb.lower() for lb in want["labels"]}]), hold})
        if s and (new or s["name"] != sent.get("state")):
            out["stateId"] = s["id"]
    return out


def push_item(conn, proj: dict, it: dict, cache: dict) -> str | None:
    """The board's change to one item, written to Linear. Outside any transaction (it calls Linear)."""
    info = team_info(proj["team_key"], cache)
    have = mirrors.link_of(conn, it["id"], TOOL)
    want = wanted(conn, it, info, have["sent"] if have else None)
    if have is None:
        if it["level"] not in ("epic", "task"):
            return None
        body = _input(want, {}, info, new=True)
        body["teamId"] = info["id"]
        if (pid := project_id_of(proj.get("linear_project"), cache)):
            body["projectId"] = pid
        if it["level"] == "epic":
            body["title"] = tracker()["epic"]["new"]["title_prefix"] + body["title"]
        made = gql(f"""mutation($input: IssueCreateInput!) {{ issueCreate(input: $input) {{
                         success issue {{ {ISSUE_FIELDS} }} }} }}""", {"input": body})["issueCreate"]
        issue = made["issue"]
        with db.transaction(conn):
            if it.get("ref") != issue["identifier"]:
                projects.retire_ref(conn, it["workspace_id"], it.get("ref"), it["id"])   # text written before (MB-625)
                conn.execute("UPDATE items SET ref = ?, revision = revision + 1, updated_at = ? WHERE id = ?",
                             (issue["identifier"], db.now(), it["id"]))
            mirrors.link(conn, projects.item(conn, it["workspace_id"], it["id"]), TOOL, issue["id"],
                         key=issue["identifier"], url=issue.get("url"), sent=remote(issue),
                         remote_updated=issue.get("updatedAt"))
        return f"made {issue['identifier']}"
    body = _input(want, have["sent"], info, new=False)
    if not body:
        return None
    done = gql(f"""mutation($id: String!, $input: IssueUpdateInput!) {{ issueUpdate(id: $id, input: $input) {{
                     success issue {{ {ISSUE_FIELDS} }} }} }}""", {"id": have["remote_id"], "input": body})["issueUpdate"]
    with db.transaction(conn):
        mirrors.remember(conn, it["id"], TOOL, remote(done["issue"]), done["issue"].get("updatedAt"))
    return f"updated {have['remote_key']}"


def _project_of(projs: list[dict], it: dict) -> dict | None:
    return next((p for p in projs if p["project_id"] == it.get("project_id")), None)


def sync_once(db_path) -> int:
    """One pass for every project Linear leads: pull, then push the board's own changes. Returns how
    many items changed on either side."""
    with _pass:
        if not api_key():
            return 0
        conn = db.connect(db_path)
        try:
            projs = led_projects(conn)
            ids, last = mirrors.changed_items(conn, TOOL)
            before = mirrors.cursor(conn, TOOL)
            if not projs:
                if last != before:
                    with db.transaction(conn):
                        mirrors.advance(conn, TOOL, last)
                return 0
            cache: dict = {}
            n = 0
            for proj in projs:
                row = conn.execute("SELECT at FROM mirror_polls WHERE project_id = ? AND tool = ?",
                                   (proj["project_id"], TOOL)).fetchone()
                if row and db.now() - row["at"] < POLL_SECONDS:
                    continue
                try:
                    with db.transaction(conn):
                        _seed_viewer(conn, proj, team_info(proj["team_key"], cache))
                    n += pull(conn, proj, cache)
                except SyncError as e:
                    log.warning("linear mirror: pulling %s: %s", proj["key"], e)
                    with db.transaction(conn):
                        _set_cursor(conn, proj["project_id"], None, str(e)[:500])
            for iid in ids:
                row = conn.execute("SELECT * FROM items WHERE id = ?", (iid,)).fetchone()
                if row is None or (proj := _project_of(projs, dict(row))) is None:
                    continue
                try:
                    if push_item(conn, proj, dict(row), cache):
                        n += 1
                    with db.transaction(conn):
                        mirrors.done(conn, iid, TOOL)
                except SyncError as e:
                    log.warning("linear mirror: pushing %s: %s", row["ref"], e)
                    with db.transaction(conn):
                        mirrors.failed(conn, iid, TOOL, str(e))
            if last != before:
                with db.transaction(conn):
                    mirrors.advance(conn, TOOL, last)
            return n
        finally:
            conn.close()


def _seed_viewer(conn, proj: dict, info: dict) -> None:
    """The key is the board owner's (James's), so Linear's viewer is that member."""
    if info.get("viewer"):
        conn.execute("""INSERT INTO identities (workspace_id, tool, remote_id, member_id, name) VALUES (?, ?, ?, ?, ?)
                        ON CONFLICT (workspace_id, tool, remote_id) DO NOTHING""",
                     (proj["workspace_id"], TOOL, info["viewer"]["id"].lower(), db.owner_member(conn),
                      info["viewer"].get("name")))
