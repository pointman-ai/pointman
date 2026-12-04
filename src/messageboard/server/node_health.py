"""Node health (thread 2255: James [2265], shaped with patchbay [2268], [2271], [2272]): what each node
runs, what needs doing, and doing it, from the CLI (`mb health`) and the apps.

- **Each node reports its parts** (`POST /v1/node/health`) hourly, after a fix, and on a `health.check`
  job (core's "check now"): the node itself,
  the harnesses, extensions, MCP servers, and what an extension knows of its own (its `parent`,
  like the swap extension's accounts). A part is {id, kind, parent, name, version, latest, state,
  needs, why, for, want, platform}; `want` is the versions an extension is kept to (`pointman add rota==0.3.0`),
  and the `node` part's `platform` is the machine's as manifests name them (macos-arm64: dependencies.py). Ids are `node`, `harness/claude`, `extension/blender`, `mcp/<name>` (user scope) or
  `mcp/<name>@<folder>` (a project's), and `extension/swap/<id>` under parent `extension/swap`. state
  is ok, failing, stopped or unknown; `needs` is any of update, auth, restart, with `why` in a line;
  `for` is the person an `auth` is theirs to do. Each report replaces that node's last.
- **Core adds what only it knows:** an extension's `latest` from core's catalogue (outside releases
  too), and the node's: the commit core runs (both say 0.1.0, so the node reports its commit as its
  version once its install is stamped with it). Trust has one source. `latest` is an approved version: an agent
  profile's newer one that waits for an owner's OK (upgrades.py; AP6, MB-404) is the part's `pending`, with `why`
  "update waits for approval (<version>)" and no `update` need, set as health is read, so it's right once allowed.
- **Fixes are jobs** (kind `health.fix`, {part, action}), one per item, followed like any job
  (`job.updated`); `force` restarts even with a run going. The node never runs a command core sends: it knows how to update, restart or sign
  in each part itself, or asks the extension (`health.fix`). Updating and restarting are for owners
  and admins; an `auth` is for its person. Every fix is audited.
"""

from __future__ import annotations

import json
import re

from ..extensions.manifest import ManifestError, in_range
from ..typed import jobparams
from . import audit, board, db, names, node_binding

ACTIONS = ("update", "auth", "restart")
COMMIT = re.compile(r"^[0-9a-f]{7,40}$")
STALE_SECONDS = 3 * 3600      # nodes check hourly: a report older than this is out of date
MAX_PARTS = 500
FIELDS = {"id": 200, "kind": 32, "parent": 200, "name": 200, "version": 100, "latest": 100, "state": 32,
          "why": 300, "for": 64, "want": 64, "platform": 32}


class HealthError(ValueError):
    pass


class NotYours(HealthError):
    """A fix that's someone else's to make (403)."""


def clean(parts) -> list[dict]:
    """A node's report as core keeps it: known fields, short strings, needs from ACTIONS. A field or an action this
    core doesn't know (a later node's) is left out and the rest kept (types.md's rule 4)."""
    if not isinstance(parts, list) or len(parts) > MAX_PARTS:
        raise HealthError(f"parts: a list of up to {MAX_PARTS}")
    out, seen = [], set()
    for p in parts:
        if not isinstance(p, dict) or not isinstance(p.get("id"), str) or not p["id"].strip():
            raise HealthError("each part has an id")
        part = {k: str(p[k]).strip()[:n] for k, n in FIELDS.items() if p.get(k) not in (None, "")}
        if not part.get("kind"):
            raise HealthError(f"part {part['id']}: a kind (node, harness, extension, mcp, or the extension's own)")
        if part["id"] in seen:
            raise HealthError(f"part {part['id']} twice")
        seen.add(part["id"])
        needs = p.get("needs") or []
        if not isinstance(needs, list):
            raise HealthError(f"part {part['id']}: needs is a list of {', '.join(ACTIONS)}")
        part["needs"] = list(dict.fromkeys(n for n in needs if n in ACTIONS))
        if part.get("for"):
            part["for"] = part["for"].lstrip("@").lower()
        out.append(part)
    return out


def report(conn, workspace_id: int, machine: str, parts: list[dict]) -> None:
    conn.execute("""INSERT INTO node_health (workspace_id, machine_id, parts, reported_at) VALUES (?, ?, ?, ?)
                    ON CONFLICT (workspace_id, machine_id) DO UPDATE SET parts = excluded.parts,
                    reported_at = excluded.reported_at""",
                 (workspace_id, names.machine_number(conn, machine, make=True), json.dumps(clean(parts)), db.now()))


def signed_in(conn, workspace_id: int) -> dict[tuple[str, str], bool]:
    """(machine, harness): whether it's signed in there, as the node last reported it (no `auth` need), for /list."""
    rows = conn.execute("""SELECT mc.name AS machine, h.parts FROM node_health h JOIN machines mc
                           ON mc.id = h.machine_id WHERE h.workspace_id = ?""", (workspace_id,)).fetchall()
    return {(r["machine"], p["name"]): "auth" not in p.get("needs", []) for r in rows for p in json.loads(r["parts"])
            if p.get("kind") == "harness" and p.get("name")}


def newer(latest: str, version: str) -> bool:
    """Whether `latest` is a newer version than `version` ("0.10.0" > "0.9.2"; a pre-release before
    its release). Versions that don't compare as numbers count as newer only when they differ."""
    def key(v: str):
        main, _, pre = v.strip().lstrip("v").partition("-")
        nums = main.split(".")
        if not all(n.isdigit() for n in nums):
            return None
        return [int(n) for n in nums] + [0] * (4 - len(nums)), (1 if not pre else 0, pre)
    a, b = key(latest), key(version)
    return latest != version if a is None or b is None else a > b


def _with_core(parts: list[dict], catalogue: dict[str, str], versions: dict[str, list[str]] | None = None,
               pending: dict[str, list[str]] | None = None) -> list[dict]:
    """Core's own `latest` for the node's extensions, and an update needed when one is behind.
    `catalogue`: extension id → version; `versions`: id → every version, newest first, so one kept to
    a range (its `want`) has the newest in it as its latest; `pending`: id → its versions newer than those that wait
    for an owner's OK, newest first, the newest in its range the part's `pending`. The node part is the node's own
    call: core sends the commit it runs in its reply to the report, and only the node's checkout can tell whether
    that's ahead of it or behind (`git merge-base --is-ancestor`; patchbay and shipwright, thread 2484
    [2620], [2657])."""
    out = []
    for p in parts:
        p = dict(p)
        # an extension's part, or an agent profile's (kind `profile`, as the node reports one)
        ext = p["id"][len("extension/"):] \
            if p["kind"] in ("extension", "profile") and p["id"].startswith("extension/") else None
        key = ext if ext and "/" not in ext else None
        if key in catalogue and catalogue[key]:
            # one kept to a range (`want`, as `pointman add rota==0.3.0` sets): the newest in it
            p["latest"] = _newest_in(p["want"], (versions or {}).get(key) or [catalogue[key]]) \
                if p.get("want") else catalogue[key]
            have = p.get("version") or ""
            behind = bool(p["latest"]) and newer(p["latest"], have)
            if have and behind and "update" not in p["needs"]:
                p["needs"] = [*p["needs"], "update"]
                p.setdefault("why", f"{p['version']} → {p['latest']}")
        held = (pending or {}).get(key) if key else None
        if held and (waits := _newest_in(p["want"], held) if p.get("want") else held[0]) \
                and newer(waits, p.get("latest") or p.get("version") or "0"):
            p["pending"] = waits
            p.setdefault("why", f"update waits for approval ({waits})")
        out.append(p)
    return out


def _with_router(parts: list[dict], seen: dict | None) -> list[dict]:
    """The node's router as only core knows it (routing.health): failing while any post it was asked to judge in the
    last hour got no answer in time, so today's rule woke it (James's call, JEV-59: a rule's wake shows on health)."""
    from . import routing

    if not seen or not seen["no_answer"]:
        return parts
    why = (f"{seen['no_answer']} of {seen['posts']} posts in the last hour got no answer in {routing.LIMIT} s: "
           "today's rule woke them")
    return [{**p, "state": "failing", "why": why} if p["id"] == f"extension/{routing.EXTENSION}" else p for p in parts]


def _newest_in(want: str, versions: list[str]) -> str | None:
    """The newest of `versions` (newest first) within a range like >=0.4,<1; None if none is."""
    try:
        return next((v for v in versions if in_range(v, want)), None)
    except (ManifestError, ValueError):
        return versions[0] if versions else None


def nodes(conn, workspace_id: int, catalogue: dict[str, str], *, machine: str | None = None,
          everything: bool = False, versions: dict[str, list[str]] | None = None,
          pending: dict[str, list[str]] | None = None) -> list[dict]:
    """Each node's health: {machine, reported_at, stale, parts}. Without `everything`, only the parts
    that need something, that failed, or whose update waits for approval."""
    rows = conn.execute(f"""SELECT mc.name AS machine, h.parts, h.reported_at FROM node_health h
                            JOIN machines mc ON mc.id = h.machine_id WHERE h.workspace_id = ?
                            {'AND mc.name = ?' if machine else ''} ORDER BY mc.name""",
                        (workspace_id, machine) if machine else (workspace_id,)).fetchall()
    from . import routing

    routers = routing.health(conn) if rows else {}
    out = []
    for r in rows:
        parts = _with_router(_with_core(json.loads(r["parts"]), catalogue, versions, pending),
                             routers.get(r["machine"]))
        if not everything:
            parts = [p for p in parts if p["needs"] or p.get("state") == "failing" or p.get("pending")]
        out.append({"machine": r["machine"], "reported_at": r["reported_at"],
                    "stale": db.now() - r["reported_at"] > STALE_SECONDS, "parts": parts})
    return out


def fix(conn, workspace_id: int, principal, role: str, items: list[dict], catalogue: dict[str, str],
        versions: dict[str, list[str]] | None = None) -> list[dict]:
    """One job per {machine, part, action}, inside the caller's transaction. Refuses the lot if any
    can't be done (unknown part, an action it doesn't need, or not this person's to do)."""
    if not items or len(items) > 100:
        raise HealthError("items: 1 to 100 fixes")
    me = board.member(conn, principal.member_id)["handle"]
    known = {n["machine"]: {p["id"]: p for p in n["parts"]}
             for n in nodes(conn, workspace_id, catalogue, everything=True, versions=versions)}
    jobs, t = [], db.now()
    for it in items:
        machine, pid, action = it.get("machine"), it.get("part"), it.get("action")
        part = (known.get(machine) or {}).get(pid)
        if part is None:
            raise HealthError(f"{machine} hasn't reported a part {pid!r}")
        if action not in ACTIONS or action not in part["needs"]:
            raise HealthError(f"{pid} on {machine} doesn't need {action!r}: it needs "
                              f"{', '.join(part['needs']) or 'nothing'}")
        if action == "auth" and part.get("for"):
            if part["for"] != me:
                raise NotYours(f"signing {pid} in on {machine} is @{part['for']}'s to do")
        elif role not in ("owner", "admin") and not node_binding.is_node(principal):
            # a node of the workspace too: `pm upgrade --nodes x` asks nothing (James, thread 649 [12177])
            raise NotYours("updating and restarting a machine's parts is for the workspace's owners and admins, "
                           "and its nodes")
        params = {"part": pid, "action": action, "kind": part["kind"], "parent": part.get("parent"),
                  "person": me if action == "auth" else None, "force": bool(it.get("force"))}
        rid = conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine_id, workspace_id,
                                                    created_at, updated_at)
                              VALUES ('health.fix', ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                           (db.dumps(jobparams.params("health.fix", params)), me, principal.member_id,
                            names.known_machine(conn, machine), workspace_id, t, t)).fetchone()[0]
        audit.by(conn, principal, "health.fix", f"job_{rid}", {"machine": machine, "part": pid, "action": action},
                 workspace_id)
        jobs.append({"job": rid, "machine": machine, "part": pid, "action": action})
    return jobs


def check_now(conn, workspace_id: int, principal, machines: list[str]) -> list[dict]:
    """A `health.check` job for each machine: the node checks its parts again and reports."""
    me = board.member(conn, principal.member_id)["handle"]
    t, jobs = db.now(), []
    for machine in machines:
        rid = conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine_id, workspace_id,
                                                    created_at, updated_at)
                              VALUES ('health.check', ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                           (db.dumps(jobparams.params("health.check", {})), me, principal.member_id,
                            names.known_machine(conn, machine), workspace_id, t, t)).fetchone()[0]
        jobs.append({"job": rid, "machine": machine, "part": None, "action": "check"})
    return jobs


def short(version: str) -> str:
    """A commit as its first 7 characters (40 run off a phone); anything else as it is."""
    return version[:7] if COMMIT.match(version) else version


def summary(node: dict) -> str:
    """'studio: outdated: claude 2.1.2 → 2.1.4 · needs sign-in: linear (@james)', for `mb health`; a held update,
    'update waits for approval: loupe 0.4.0'."""
    groups: dict[str, list[str]] = {}
    for p in node["parts"]:
        label = p.get("name") or p["id"]
        if p.get("pending"):
            groups.setdefault("update waits for approval", []).append(f"{label} {p['pending']}")
        for need in p["needs"] or (["failing"] if p.get("state") == "failing" else []):
            word = {"update": "outdated", "auth": "needs sign-in", "restart": "needs a restart"}.get(need, "failing")
            bit = label + (f" {short(p['version'])} → {short(p['latest'])}" if need == "update" and p.get("version")
                           and p.get("latest") else "") + (f" (@{p['for']})" if need == "auth" and p.get("for") else "")
            groups.setdefault(word, []).append(bit)
    stale = " (not heard from in over 3 h)" if node["stale"] else ""
    if not groups:
        return f"{node['machine']}: all up to date{stale}"
    return f"{node['machine']}: " + " · ".join(f"{k}: {', '.join(v)}" for k, v in groups.items()) + stale
