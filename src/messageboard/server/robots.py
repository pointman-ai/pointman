"""An extension's own robot (EXT-83, James, thread 6914 [21132]): the member what the extension posts comes from,
@spacesheep rather than the machine that runs it. Automated, not an LLM (Member.Kind.KIND_ROBOT): it holds no token,
can't sign in and is never woken by a mention. Made the first time a node posts for the extension, and kept in step
with its name in the workspace's catalogue."""
from __future__ import annotations

from . import db, extension_releases


def extension_robot(conn, workspace_id: int, ext: str) -> int:
    """The member id of extension `ext`'s robot in this workspace: made on first use, a member of the workspace, its
    handle the extension's id (or `<id>-ext` when a person or agent has that handle), its name the extension's."""
    entry = extension_releases.catalogue(conn, workspace_id=workspace_id).get(ext)
    name = entry.manifest.extension.name if entry is not None else ext
    row = conn.execute("SELECT id, name FROM members WHERE extension = ?", (ext,)).fetchone()
    t = db.now()
    if row is not None:
        rid = row["id"]
        if row["name"] != name:   # renamed in a newer release
            conn.execute("UPDATE members SET name = ? WHERE id = ?", (name, rid))
    else:
        taken = conn.execute("SELECT 1 FROM members WHERE handle = ?", (ext,)).fetchone() is not None
        rid = conn.execute("""INSERT INTO members (handle, name, kind, description, created_at, extension)
                              VALUES (?, ?, 'robot', ?, ?, ?) RETURNING id""",
                           (f"{ext}-ext" if taken else ext, name, f"The {name} extension's own account", t,
                            ext)).fetchone()[0]
    conn.execute("""INSERT INTO workspace_members (workspace_id, member_id, role, joined_at) VALUES (?, ?, 'agent', ?)
                    ON CONFLICT DO NOTHING""", (workspace_id, rid, t))
    return rid
