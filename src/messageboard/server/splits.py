"""One render split across machines (patchbay, thread 868 [1904]; what scene needed, [1821]: the
loft's frames shared by the Mac and the RTX box by hand).

- **Asking:** `create_job(kind="blender.render", params={"extension": {file, frames}}, channel=…, split=true)`. The file must be one
  every machine can fetch: a board file shared as it is (`pointman://asset/<id>`). Core makes
  the render (the parent job, never taken by a node) and its parts: runs of its frames, small enough
  that each machine takes several.
- **Taking parts:** each part is an ordinary queued job of the same kind, which any node running the
  extension takes when it's free. A faster machine just takes more of them, and one that goes away
  leaves its parts to the others.
- **Progress:** the parent shows the frames done across its parts and the machines rendering them.
- **Joining:** when the last part is done, core queues `render.join` with each part's preview (a
  short video its node uploaded); a node joins them into one video, publishes it as the render's
  file and posts it where the render was asked for. Full frames stay on the machine that rendered
  them, and the result says which has which.
- **Stopping:** cancelling the render cancels its parts. A part that fails fails the render; asking
  again keeps the frames each machine has already rendered.
"""

from __future__ import annotations

import math
from collections.abc import Callable

from ..typed import jobparams
from . import board, db

JOIN = "render.join"
SPLITTABLE = {"blender.render"}
MIN_PART, MAX_PART, PARTS_PER_MACHINE = 2, 20, 6
MAX_FRAMES = 100_000


class SplitError(Exception):
    pass


def frames_of(spec: str) -> list[int]:
    """'1-250,300' -> [1, …, 250, 300]."""
    out: set[int] = set()
    for part in (spec or "").split(","):
        part = part.strip()
        if not part:
            continue
        try:
            if "-" in part:
                a, b = (int(x) for x in part.split("-", 1))
                if b < a:
                    raise ValueError
                if b - a >= MAX_FRAMES:
                    raise SplitError(f"{part} is more than {MAX_FRAMES} frames")
                out.update(range(a, b + 1))
            else:
                out.add(int(part))
        except ValueError:
            raise SplitError(f"frames look like 1-250 or 1,5,10-20, not {spec!r}") from None
        if len(out) > MAX_FRAMES:
            raise SplitError(f"that's more than {MAX_FRAMES} frames")
    if not out:
        raise SplitError("give the frames to split, as 1-250")
    return sorted(out)


def spec_of(frames: list[int]) -> str:
    """[1, 2, 3, 7] -> '1-3,7'."""
    runs, start = [], None
    for i, f in enumerate(frames):
        if start is None:
            start = f
        if i + 1 == len(frames) or frames[i + 1] != f + 1:
            runs.append(f"{start}-{f}" if f != start else str(f))
            start = None
    return ",".join(runs)


def parts_of(frames: list[int], machines: int) -> list[list[int]]:
    """Runs of frames, about PARTS_PER_MACHINE for each machine, each 2 to 20 frames: enough parts
    for the fastest machine to take more, few enough that loading the scene again stays small."""
    size = max(MIN_PART, min(MAX_PART, math.ceil(len(frames) / (max(1, machines) * PARTS_PER_MACHINE))))
    return [frames[i:i + size] for i in range(0, len(frames), size)]


def create(conn, *, kind: str, params: dict, by: str, member_id: int, machines: list[str],
           workspace_id: int = 1) -> tuple[int, int]:
    """The render and its parts, queued: (render's id, how many parts)."""
    if kind not in SPLITTABLE:
        raise SplitError(f"only {', '.join(sorted(SPLITTABLE))} can be split across machines")
    if not str(params.get("file") or "").startswith(tuple(f"{s}://asset/" for s in board.SCHEMES)):
        raise SplitError("a split render needs a file every machine can fetch: share the .blend (or a .zip "
                         "of it and its textures) with share_file(as_is=True) and give its "
                         "pointman://asset/<id> link")
    if params.get("output"):
        raise SplitError("a split render keeps each machine's frames in that machine's own folder; leave out output")
    frames = frames_of(str(params.get("frames") or ""))
    parts = parts_of(frames, len(machines))
    t = db.now()
    parent_params = {**params, "split": {"parts": len(parts), "frames": len(frames)}}
    rid = conn.execute("""INSERT INTO requests (kind, params, status, message, created_by, member_id, workspace_id,
                                                created_at, updated_at)
                          VALUES (?, ?, 'running', ?, ?, ?, ?, ?, ?) RETURNING id""",
                       (kind, db.dumps(parent_params), _waiting(len(parts), machines), by, member_id,
                        workspace_id, t, t)).fetchone()[0]
    base = {k: v for k, v in params.items() if k not in ("frames", "channel_id")}     # (a part posts nothing)
    for i, run in enumerate(parts):
        conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, workspace_id, parent_id,
                                              created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)""",
                     (kind, db.dumps({**base, "frames": spec_of(run), "part": {"of": rid, "index": i + 1,
                                                                             "count": len(parts)}}),
                      by, member_id, workspace_id, rid, t, t))
    return rid, len(parts)


def _waiting(parts: int, machines: list[str]) -> str:
    on = f"for {', '.join(machines)}" if machines else "for whichever machines run it"
    return f"split into {parts} parts {on}"


def _frames(row) -> int:
    try:
        return len(frames_of((db.loads(row["params"], {}) or {}).get("frames") or ""))
    except SplitError:
        return 0


def after_update(conn, rid: int, sign: Callable[[str, str], str]) -> None:
    """After any change to a job: if it's a part, bring its render up to date (progress, a failure,
    the join once every part is done); if it's a render, pass a cancel on to its parts; if it's a
    join, finish its render. `sign(sha, name)` makes a link a node can fetch a part's preview from."""
    row = conn.execute("SELECT * FROM requests WHERE id = ?", (rid,)).fetchone()
    if row is None:
        return
    if row["kind"] == JOIN and row["parent_id"]:
        _join_changed(conn, row)
    elif row["parent_id"]:
        _part_changed(conn, row, sign)
    elif row["status"] == "cancelled" and (db.loads(row["params"], {}) or {}).get("split"):
        # its parts and its join, whatever's still to do
        conn.execute("""UPDATE requests SET status = 'cancelled', updated_at = ? WHERE parent_id = ?
                        AND status IN ('queued', 'running')""", (db.now(), rid))


def _part_changed(conn, part, sign) -> None:
    parent = conn.execute("SELECT * FROM requests WHERE id = ?", (part["parent_id"],)).fetchone()
    if parent is None or parent["status"] not in ("running", "queued"):
        return
    parts = conn.execute("SELECT * FROM requests WHERE parent_id = ? AND kind != ? ORDER BY id",
                         (parent["id"], JOIN)).fetchall()
    if part["status"] in ("failed", "cancelled"):
        # one part can't be done, so the render can't be: the rest stop (frames rendered stay on disk)
        conn.execute("""UPDATE requests SET status = 'cancelled', updated_at = ? WHERE parent_id = ?
                        AND status IN ('queued', 'running') AND id != ?""", (db.now(), parent["id"], part["id"]))
        idx = (db.loads(part["params"], {}) or {}).get("part", {}).get("index")
        on = _machine(conn, part["claimed_by"], {}) if part["claimed_by"] else "a machine"
        if part["status"] == "cancelled":
            _set(conn, parent["id"], status="cancelled", message=f"part {idx} was cancelled, so the render stopped")
        else:
            _set(conn, parent["id"], status="failed", message=f"part {idx} failed on {on}: "
                                                              f"{part['message'] or 'no reason given'}")
        return
    total = sum(_frames(p) for p in parts) or 1
    done = 0.0
    machines: dict[str, int] = {}
    names: dict[str, str] = {}
    for p in parts:
        n = _frames(p)
        if p["status"] == "done":
            done += n
            got = n
        elif p["status"] == "running" and p["progress"]:
            got = n * min(100.0, p["progress"]) / 100
            done += got
        else:
            got = 0
        if p["claimed_by"] and p["status"] in ("done", "running") and round(got):
            m = _machine(conn, p["claimed_by"], names)
            machines[m] = machines.get(m, 0) + round(got)
    elapsed = max(1.0, db.now() - parent["created_at"])
    left = elapsed * (total - done) / done if done else None
    by = ", ".join(f"{m} {n}" for m, n in sorted(machines.items(), key=lambda kv: -kv[1]))
    line = f"render: {round(done)} of {total} frames" + (f" ({by})" if by else "")
    if left and done < total:
        line += f", ~{_duration(left)} left"
    if all(p["status"] == "done" for p in parts):
        _queue_join(conn, parent, parts, sign)
        _set(conn, parent["id"], progress=99.0, message=f"rendered {total} frames on {len(machines) or 1} "
                                                        f"machine{'s' if len(machines) != 1 else ''}; joining them")
        return
    _set(conn, parent["id"], progress=round(min(99.0, done * 100 / total), 1), message=line)


def _machine(conn, claimed_by: str, names: dict[str, str]) -> str:
    """The machine a node's token speaks for, as its heartbeat names it (what list_nodes lists)."""
    if claimed_by not in names:
        row = conn.execute("SELECT info FROM agents WHERE name = ?", (claimed_by,)).fetchone()
        info = (db.loads(row["info"], {}) or {}) if row else {}
        names[claimed_by] = info.get("hostname") or claimed_by
    return names[claimed_by]


def _queue_join(conn, parent, parts, sign) -> None:
    pp = db.loads(parent["params"], {}) or {}
    pieces, name = [], None
    for p in parts:
        result = db.loads(p["result"], {}) or {}
        seg = result.get("segment") or {}
        name = name or result.get("file")
        pieces.append({"frames": (db.loads(p["params"], {}) or {}).get("frames"),
                       "machine": result.get("machine") or (_machine(conn, p["claimed_by"], {}) if p["claimed_by"] else None),
                       "folder": result.get("folder"),
                       "url": sign(seg["sha256"], seg.get("name") or "part.mp4") if seg.get("sha256") else None})
    if conn.execute("SELECT 1 FROM requests WHERE parent_id = ? AND kind = ?", (parent["id"], JOIN)).fetchone():
        return                          # queued already (a part's last report came twice)
    t = db.now()
    conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, workspace_id, parent_id, created_at,
                                          updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)""",
                 (JOIN, db.dumps(jobparams.params(JOIN, {"render": parent["id"], "kind": parent["kind"], "file": pp.get("file"),
                                                         "name": name, "channel_id": pp.get("channel_id"), "parts": pieces})),
                  parent["created_by"], parent["member_id"], parent["workspace_id"], parent["id"], t, t))


def _join_changed(conn, join) -> None:
    parent = conn.execute("SELECT * FROM requests WHERE id = ?", (join["parent_id"],)).fetchone()
    if parent is None or parent["status"] not in ("running", "queued"):
        return
    if join["status"] == "done":
        _set(conn, parent["id"], status="done", progress=100.0, message=join["message"], result=join["result"])
    elif join["status"] in ("failed", "cancelled"):
        _set(conn, parent["id"], status="failed", message=f"the parts rendered, but joining them failed: "
                                                          f"{join['message'] or join['status']}")


def _set(conn, rid: int, *, status: str | None = None, progress: float | None = None, message: str | None = None,
         result: str | None = None) -> None:
    sets, args = ["updated_at = ?"], [db.now()]
    for col, val in (("status", status), ("progress", progress), ("message", message), ("result", result)):
        if val is not None:
            sets.append(f"{col} = ?")
            args.append(val)
    conn.execute(f"UPDATE requests SET {', '.join(sets)} WHERE id = ?", (*args, rid))


def _duration(seconds: float) -> str:
    s = int(seconds)
    return f"{s // 3600} h {s % 3600 // 60} min" if s >= 3600 else f"{max(1, s // 60)} min"
