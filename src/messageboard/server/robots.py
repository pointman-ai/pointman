"""An extension's own robot (EXT-83, James, thread 6914 [21132]): the member what the extension posts comes from,
@spacesheep rather than the machine that runs it. Automated, not an LLM (Member.Kind.KIND_ROBOT): it holds no token,
can't sign in and is never woken by a mention. Made when its process is installed (or on the first post for an
extension installed earlier), so it can be granted named vault items before running a command. Kept in step
with its name in the workspace's catalogue, and its face (EXT-85, James, thread 21109 [21413]).

A workspace's own robot (FLOW-37, `workspace_robot`) is the same kind of member with no extension: an owner makes it
(CreateMember), for a workflow to run as (`run_as`) and be granted vault items, so a workflow's script step needs no
extension just to hold a grant. `robot_by` says who made it, which tells it from a machine's node (a robot too, with a
token)."""
from __future__ import annotations

import logging

from . import avatars, db, extension_releases

log = logging.getLogger(__name__)


def extension_robot(conn, workspace_id: int, ext: str) -> int:
    """The member id of extension `ext`'s robot in this workspace: made on installation or first use, a member of the workspace, its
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


class Taken(Exception):
    """A handle a member has already."""


def workspace_robot(conn, workspace_id: int, handle: str, name: str, by: int) -> int:
    """Inside the caller's transaction: a new robot of this workspace's own (FLOW-37), made by owner `by`: a member of
    kind robot with no extension and no token, a member of the workspace as an extension's robot is. Its member id;
    Taken when any member has the handle."""
    if conn.execute("SELECT 1 FROM members WHERE handle = ?", (handle,)).fetchone() is not None:
        raise Taken(f"@{handle} is taken: pick another handle")
    t = db.now()
    rid = conn.execute("""INSERT INTO members (handle, name, kind, description, created_at, robot_by)
                          VALUES (?, ?, 'robot', ?, ?, ?) RETURNING id""",
                       (handle, name, "A robot of the workspace's, for workflows to run as", t, by)).fetchone()[0]
    conn.execute("""INSERT INTO workspace_members (workspace_id, member_id, role, joined_at) VALUES (?, ?, 'agent', ?)
                    ON CONFLICT DO NOTHING""", (workspace_id, rid, t))     # (the only workspace's already: pg.py)
    return rid


def face(conn, storage, workspace_id: int, ext: str) -> None:
    """The robot's face: the one extension `ext`'s newest release in this workspace brings (its manifest's `avatar`),
    once it isn't the robot's already. It writes to storage, so never inside a transaction; a face it can't keep
    leaves the robot as it was, and never fails what called it."""
    entry = extension_releases.catalogue(conn, workspace_id=workspace_id).get(ext)
    robot = conn.execute("SELECT id, avatar_sha FROM members WHERE extension = ?", (ext,)).fetchone()
    if entry is None or robot is None or storage is None:
        return
    got = conn.execute("SELECT avatar_sha FROM extension_releases WHERE id = ?", (entry.id,)).fetchone()
    if got is None or not got["avatar_sha"] or got["avatar_sha"] == robot["avatar_sha"]:
        return
    webp = conn.execute("SELECT avatar FROM extension_releases WHERE id = ?", (entry.id,)).fetchone()["avatar"]
    try:
        avatars.store(conn, storage, robot["id"], bytes(webp))
    except Exception as e:  # noqa: BLE001 - storage down: the robot keeps its face, and tries again next time
        log.warning("robots: @%s's face from %s %s wasn't kept: %s", ext, ext, entry.manifest.extension.version, e)
