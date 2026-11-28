"""Where each of a workspace's extensions is meant to be, and what changed about one (James, thread 10562 [10780]:
MCP servers are extensions, and an extension is on every node unless it says which).

- **Scope** is "all", or machines' names. An MCP server keeps its own (mcp_servers.py, `nodes`). A packaged one
  (Spacesheep, Rota) has one once it's installed from the apps or `pm add` (extension_scopes), or once any of the
  workspace's nodes runs it: then it's "all" until someone narrows it (James, thread 649 [17696]: "node configured
  extensions auto install on new machines"; `adopt`, and `backfill` for the nodes heard from before). Removed from
  every node, its scope is no machines, not no scope, so a node still running it isn't taken as asking for it.
- **A node that connects** is sent the installs its scope says it's missing (`extension.install` jobs), once for
  each change of scope: a node that says no isn't asked again until the scope changes. One that drives an app on
  the machine (its manifest's `detect`: Resolve, Blender) goes only where the node's heartbeat says it detected it
  (`detected`), so a node is asked again when its heartbeat first says so.
- **A change** (an MCP server's record, a grant, an install, a sign-in) is a row of extension_changes, whose event
  `extension.updated` tells the apps which extension and how.
"""

from __future__ import annotations

from ..typed import jobparams
from . import db, names

ALL = "all"
CHANGES = ("added", "changed", "removed", "granted", "revoked", "installed", "uninstalled", "signed_in")

# the machines whose nodes run an extension now, from the stream (app.py sets it to the Streams' view)
running_on = lambda workspace_id, extension: set()  # noqa: E731
# the workspace's nodes on the stream that take installs, each (machine, its token's name, what it has): app.py sets it
installing = lambda workspace_id: []  # noqa: E731


def get(conn, workspace_id: int, extension: str) -> dict | None:
    """A packaged extension's scope, `{"nodes": "all" | [machines], "want": …, "updated_at": …}`, or None."""
    r = conn.execute("SELECT nodes, want, updated_at FROM extension_scopes WHERE workspace_id = ? AND extension = ?",
                     (workspace_id, extension)).fetchone()
    if r is None:
        return None
    return {"nodes": db.loads(r["nodes"], ALL), "want": r["want"], "updated_at": r["updated_at"]}


def put(conn, workspace_id: int, extension: str, nodes, want: str | None, by: int | None) -> None:
    conn.execute("""INSERT INTO extension_scopes (workspace_id, extension, nodes, want, updated_by, updated_at)
                    VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT (workspace_id, extension) DO UPDATE SET
                    nodes = excluded.nodes, want = excluded.want, updated_by = excluded.updated_by,
                    updated_at = CASE WHEN extension_scopes.nodes = excluded.nodes
                                       AND extension_scopes.want IS NOT DISTINCT FROM excluded.want
                                      THEN extension_scopes.updated_at ELSE excluded.updated_at END""",
                 (workspace_id, extension, db.dumps(nodes), want, by, db.now()))


def drop(conn, workspace_id: int, extension: str, by: int | None = None) -> None:
    """Meant to be on no node: kept as a scope of no machines, so a node that runs it still (one that was off when
    it was removed) isn't adopted as asking for it everywhere."""
    put(conn, workspace_id, extension, [], None, by)


def forget(conn, workspace_id: int, extension: str) -> None:
    """No scope at all: it's gone from the workspace's catalogue."""
    conn.execute("DELETE FROM extension_scopes WHERE workspace_id = ? AND extension = ?", (workspace_id, extension))


def packaged(conn, workspace_id: int) -> dict:
    """The workspace's own packaged extensions, each one's newest manifest: not its MCP servers, nor harnesses
    (they're installed from their makers, and say where they are themselves)."""
    from . import extension_releases

    servers = {r["name"] for r in conn.execute("SELECT name FROM mcp_servers WHERE workspace_id = ?", (workspace_id,))}
    return {i: e.manifest for i, e in extension_releases.catalogue(conn, workspace_id=workspace_id).items()
            if i not in servers and e.manifest.harness is None}


def gated(m) -> bool:
    """Whether it drives an app on the machine, so it goes only where that app is (its manifest's `detect`)."""
    return any(m.detect.model_dump().values())


def adopt(conn, workspace_id: int, seen: set[str], known: dict | None = None, but: str | None = None) -> list[str]:
    """The packaged extensions in `seen` (what a node of the workspace runs) that have no scope yet: on every node
    from now on, and sent at once to the workspace's nodes on the stream that miss them (but `but`, whose caller
    sends its own), not only to the next to connect (shipwright, thread 649 [17727]). Returns them."""
    known = packaged(conn, workspace_id) if known is None else known
    new = sorted(i for i in seen if i in known and get(conn, workspace_id, i) is None)
    for i in new:
        put(conn, workspace_id, i, ALL, None, None)
        changed(conn, workspace_id, i, "changed")
    if new:
        for machine, token, has in installing(workspace_id):
            if machine and machine != but:
                for ext, want in missing(conn, workspace_id, machine, has, detected_on(conn, token), known):
                    queue(conn, workspace_id, machine, ext, "extension.install", want)
    return new


BACKFILL_DAYS = 30      # nodes heard from in this long count for `backfill`


def backfill(conn) -> int:
    """`adopt` for what every workspace's nodes said they run in their last heartbeat (at core's start: those that
    ran an extension before it had a scope). Returns how many scopes it made."""
    seen: dict[int, set[str]] = {}
    for r in conn.execute("""SELECT m.workspace_id, a.info FROM agents a JOIN tokens t ON t.name = a.name
                             AND t.kind = 'node' JOIN workspace_members m ON m.member_id = t.member_id
                             WHERE a.last_seen > ?""", (db.now() - BACKFILL_DAYS * 86400,)).fetchall():
        info = db.loads(r["info"], {}) or {}
        exts = info.get("extensions") if isinstance(info, dict) else None
        seen.setdefault(r["workspace_id"], set()).update(
            e["id"] for e in exts or [] if isinstance(e, dict) and isinstance(e.get("id"), str))
    n = 0
    for ws, ids in seen.items():
        if ids:
            with db.transaction(conn):
                n += len(adopt(conn, ws, ids))
    return n


def scope(conn, workspace_id: int, extension: str):
    """What the list shows as an entry's `scope`: an MCP server's nodes, a packaged one's scope, else the machines
    running it now (sorted)."""
    r = conn.execute("SELECT nodes FROM mcp_servers WHERE workspace_id = ? AND name = ?",
                     (workspace_id, extension)).fetchone()
    if r is not None:
        return db.loads(r["nodes"], ALL)
    got = get(conn, workspace_id, extension)
    if got is not None:
        return got["nodes"]
    return sorted(m for m in running_on(workspace_id, extension) if m)


def scopes(conn, workspace_id: int):
    """`scope` for any of a workspace's extensions, its MCP servers' and packaged scopes read in one statement, not
    two for each (the list read them entry by entry: 56 of GET …/extensions' 71 statements; VEL-9)."""
    servers, packaged = {}, {}
    for r in conn.execute("""SELECT 0 AS packaged, name, nodes FROM mcp_servers WHERE workspace_id = ?
                             UNION ALL SELECT 1, extension, nodes FROM extension_scopes WHERE workspace_id = ?""",
                          (workspace_id, workspace_id)):
        (packaged if r["packaged"] else servers)[r["name"]] = r["nodes"]

    def of(extension: str):
        got = servers.get(extension, packaged.get(extension))
        if got is not None:
            return db.loads(got, ALL)
        return sorted(m for m in running_on(workspace_id, extension) if m)
    return of


def machines(conn, workspace_id: int, extension: str) -> list[str]:
    """The machines an extension is on, or meant to be ("all": every machine with a node in the workspace)."""
    from . import mcp_servers

    s = scope(conn, workspace_id, extension)
    return mcp_servers.machines_of(conn, workspace_id) if s == ALL else list(s)


def changed(conn, workspace_id: int, extension: str, change: str, by: int | None = None) -> None:
    """extension.updated for the apps: which extension, how, and who (a member's id) when someone did it (inside
    the caller's transaction)."""
    assert change in CHANGES, change
    conn.execute("INSERT INTO extension_changes (workspace_id, extension, change, at, by_member) VALUES (?, ?, ?, ?, ?)",
                 (workspace_id, extension, change, db.now(), by))


# ---------------------------------------------------------------- a node that connects


def missing(conn, workspace_id: int, machine: str, has: set[str], detected: set[str] | None = None,
            known: dict | None = None) -> list[tuple[str, str | None]]:
    """The packaged extensions this machine is meant to have and doesn't report, with their `want`, leaving out
    any it was already sent an install of since its scope last changed (done, failed or waiting), and those that
    drive an app its heartbeat hasn't said it detected (`detected`; None: no heartbeat yet)."""
    known = packaged(conn, workspace_id) if known is None else known
    out = []
    for r in conn.execute("SELECT extension, nodes, want, updated_at FROM extension_scopes WHERE workspace_id = ? "
                          "ORDER BY extension", (workspace_id,)).fetchall():
        nodes = db.loads(r["nodes"], ALL)
        if r["extension"] in has or (nodes != ALL and machine not in nodes):
            continue
        m = known.get(r["extension"])
        if m is not None and gated(m) and r["extension"] not in (detected or set()):
            continue
        sent = conn.execute(f"""SELECT 1 FROM requests WHERE kind = 'extension.install'
                                AND {names.machine_is('machine_id')}
                                AND workspace_id = ? AND {db.json_text('params', 'id')} = ? AND created_at >= ?
                                LIMIT 1""", (machine, workspace_id, r["extension"], r["updated_at"])).fetchone()
        if sent is None:
            out.append((r["extension"], r["want"]))
    return out


def queue(conn, workspace_id: int, machine: str, extension: str, kind: str, want: str | None = None,
          version: str | None = None, by: tuple[str, int | None] = ("core", None)) -> int:
    """An `extension.install` or `extension.remove` job for one machine's node. Returns its id. An install's
    extension's vault items are sealed for that machine first (ext_vault.follow), so they're there when it starts."""
    if kind == "extension.install":
        from . import ext_vault      # ext_vault → mcp_servers → this module

        ext_vault.follow(conn, workspace_id, machine, extension)
    t = db.now()
    params = {"id": extension, **({"version": version} if version else {}), **({"want": want} if want is not None else {})}
    return conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine_id, workspace_id,
                                                 created_at, updated_at)
                           VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                        (kind, db.dumps(jobparams.params(kind, params)), by[0], by[1],
                         names.known_machine(conn, machine), workspace_id, t, t)).fetchone()[0]


def connected(conn, workspace_id: int | None, machine: str | None, has: set[str],
              detected: set[str] | None = None) -> list[int]:
    """A node on `machine` connected (or its heartbeat said what it detects), reporting `has`: what it runs that has
    no scope yet adopted, and the installs it's missing, queued. Returns the jobs."""
    if not workspace_id or not machine:
        return []
    with db.transaction(conn):
        known = packaged(conn, workspace_id)
        adopt(conn, workspace_id, has, known, but=machine)
        return [queue(conn, workspace_id, machine, ext, "extension.install", want)
                for ext, want in missing(conn, workspace_id, machine, has, detected, known)]


def detected_on(conn, token_name: str) -> set[str] | None:
    """What a node's last heartbeat said it could add (its `detected`), or None if it hasn't said."""
    r = conn.execute("SELECT info FROM agents WHERE name = ?", (token_name,)).fetchone()
    info = (db.loads(r["info"], {}) or {}) if r is not None else {}
    got = info.get("detected") if isinstance(info, dict) else None
    return {d for d in got if isinstance(d, str)} if isinstance(got, list) else None
