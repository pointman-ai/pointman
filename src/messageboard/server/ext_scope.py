"""Where each of a workspace's extensions is meant to be, and what changed about one (James, thread 10562 [10780]:
MCP servers are extensions, and an extension is on every node unless it says which).

- **Scope** is "all", or machines' names. An MCP server keeps its own (mcp_servers.py, `nodes`). A packaged one
  (Spacesheep, Rota) has one once it's installed from the apps or `pm add` (extension_scopes); until then it's
  where its nodes run it now.
- **A node that connects** is sent the installs its scope says it's missing (`extension.install` jobs), once for
  each change of scope: a node that says no isn't asked again until the scope changes.
- **A change** (an MCP server's record, a grant, an install, a sign-in) is a row of extension_changes, whose event
  `extension.updated` tells the apps which extension and how.
"""

from __future__ import annotations

from . import db

ALL = "all"
CHANGES = ("added", "changed", "removed", "granted", "revoked", "installed", "uninstalled", "signed_in")

# the machines whose nodes run an extension now, from the stream (app.py sets it to the Streams' view)
running_on = lambda workspace_id, extension: set()  # noqa: E731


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
                    updated_at = excluded.updated_at""",
                 (workspace_id, extension, db.dumps(nodes), want, by, db.now()))


def drop(conn, workspace_id: int, extension: str) -> None:
    conn.execute("DELETE FROM extension_scopes WHERE workspace_id = ? AND extension = ?", (workspace_id, extension))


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


def machines(conn, workspace_id: int, extension: str) -> list[str]:
    """The machines an extension is on, or meant to be ("all": every machine with a node in the workspace)."""
    from . import mcp_servers

    s = scope(conn, workspace_id, extension)
    return mcp_servers.machines_of(conn, workspace_id) if s == ALL else list(s)


def changed(conn, workspace_id: int, extension: str, change: str) -> None:
    """extension.updated for the apps: which extension, and how (inside the caller's transaction)."""
    assert change in CHANGES, change
    conn.execute("INSERT INTO extension_changes (workspace_id, extension, change, at) VALUES (?, ?, ?, ?)",
                 (workspace_id, extension, change, db.now()))


# ---------------------------------------------------------------- a node that connects


def missing(conn, workspace_id: int, machine: str, has: set[str]) -> list[tuple[str, str | None]]:
    """The packaged extensions this machine is meant to have and doesn't report, with their `want`, leaving out
    any it was already sent an install of since its scope last changed (done, failed or waiting)."""
    out = []
    for r in conn.execute("SELECT extension, nodes, want, updated_at FROM extension_scopes WHERE workspace_id = ? "
                          "ORDER BY extension", (workspace_id,)).fetchall():
        nodes = db.loads(r["nodes"], ALL)
        if r["extension"] in has or (nodes != ALL and machine not in nodes):
            continue
        sent = conn.execute(f"""SELECT 1 FROM requests WHERE kind = 'extension.install' AND machine = ?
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
    return conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine, workspace_id,
                                                 created_at, updated_at)
                           VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                        (kind, db.dumps(params), by[0], by[1], machine, workspace_id, t, t)).fetchone()[0]


def connected(conn, workspace_id: int | None, machine: str | None, has: set[str]) -> list[int]:
    """A node on `machine` connected, reporting `has`: the installs it's missing, queued. Returns the jobs."""
    if not workspace_id or not machine:
        return []
    with db.transaction(conn):
        return [queue(conn, workspace_id, machine, ext, "extension.install", want)
                for ext, want in missing(conn, workspace_id, machine, has)]
