"""Panes: one kind of pane, fed by a node (docs/dev/panes.md; James, thread 4815; core's part MB-339).

An extension lives on a node, and a pane shows what that node sends it, in a format every app draws
natively: `blocks`, `board` or `page` (a terminal is a pane too, with terminals.py's own frames). A
person's app asks core for one (POST …/panes); core sends the machine's node `pane.open`, then relays
`pane` and `pane_ctl` frames by id between that node and the person's apps, here in memory (the Relay),
as it does a terminal's. Unlike a terminal's, a pane's frames aren't sealed: they're the person's own
view of their extension's data, and every one of their apps shows the same pane.

Core checks each frame's shape and size, keeps the last content of a `blocks` or `board` pane (its
`set` with its patches applied) as the person's snapshot of what it shows, and closes a pane as it
closes a terminal: either side says so, 30 idle minutes, its node gone (the apps keep the snapshot,
"as of"), the person's apps gone 30 s, a day old, or no node took it in 60 s. Opens and closes are
audited; content never is.

A `video` pane (docs/dev/video.md) and a `call` pane (docs/dev/call.md) are the exceptions, DIRECT_ONLY: their
frames are sealed and go on a direct path only, never through core, which drops any `pane` frame for one either
way. The open carries a key sealed to the machine and a device's signature (terminals-signing.md), which core
checks and passes to the node. Core relays only their `pane_ctl`: where the node can be reached, whether a path
is attached (one that's direct is never idle here), and how many bytes went down its paths (and, for a call, up
them), recorded when it closes.

A pane that opens on every node (`machines = "all"`, EXT-65) opens as a group: one ordinary pane per machine, each
member after the first recording the first as its `group_of`. Its person closing the first (a close from their app,
DELETE, or the app's `panes_held` leaving it out) closes the rest too, as today's apps know only the first
(loupe, thread 17979 [18911]). A member closed alone, or the first's node going away, closes nothing else
(waterfall, [18915]): the apps keep showing the other machines meanwhile.

A pane outlives a dropped node stream, and core's own restart: it waits RESUME_SECONDS for its node to
come back and claim it (`pane_ctl resume`, straight after the node's hello), holding the apps' frames
meanwhile, and the node sends its content afresh. One nobody claims closes then, as `node_gone` (or
`core restarted`), its apps keeping what it last showed.

A person's layout is theirs, in `layouts`, one per workspace: windows, each with tabs, each tab a tree
of splits and panes (James, 5179 [5226]). A pane's address is `w1:t2:p3` (window 1, tab 2, pane 3 in
reading order). The layout has a version that guards against two devices
saving over each other, and saving it is a `layout.updated` event for that person's apps only.

Each device keeps its own layout (James, thread 7235): only the devices its person set to share use one
layout between them (the row with no device), and none share until they say so. A token with no device
(the CLI's, a node's) reads and saves the shared one. An app's device is the one its token registered
(devices.py), and a `layout.updated` reaches only the apps whose device uses that layout.
"""

from __future__ import annotations

import asyncio
import hashlib
import json
import logging
import re
import threading
import time
from dataclasses import dataclass, field
from datetime import datetime, timezone

from ..typed import jobparams
from . import audit, db, numbers, otel, terminals

log = logging.getLogger("messageboard.panes")

OPEN_KIND = "pane.open"
FORMATS = ("blocks", "board", "page", "video", "call")
VIDEO = "video"                         # pictures (and sound) node to app (docs/dev/video.md)
CALL = "call"                           # sound both ways (docs/dev/call.md)
DIRECT_ONLY = (VIDEO, CALL)             # sealed, on a direct path only: none of their frames through core
KEPT = ("blocks", "board")              # what core keeps a snapshot of: a page's files are the node's alone
IDLE_SECONDS = 30 * 60                  # no frame either way for this long: closed
APP_GRACE_SECONDS = 30                  # the person's apps all gone this long: closed
UNTAKEN_SECONDS = 60                    # no node took pane.open by then: closed
MAX_SECONDS = 24 * 3600                 # whatever happens, closed after a day
SWEEP_SECONDS = 10                      # also how often a patched snapshot is saved
OPEN_PER_PERSON = 32
MAX_CONTENT = 1 << 20                   # a pane's content, as JSON: the stream's frame limit
HELD_GRACE = 5                          # an app's panes_held spares panes opened this recently (in flight)
RESUME_SECONDS = 60                     # a pane whose node left (or core restarted) waits this long for its claim
CLAIM_SECONDS = 5                       # a node back on the stream claims its machine's panes by then, or they close
COUNT_SECONDS = 60                      # a direct-only pane core closed waits this long for its node's `closed` and count
MAX_CLAIMS = 256                        # panes one resume names
MAX_TARGET = 4096                       # a pane's target and context, as JSON
MAX_STATE = 4096                        # a pane's state (where it's at, either side writes it), as JSON
ITEM_KEY = re.compile(r"[A-Z][A-Z0-9]{1,9}-[0-9]{1,6}")
MAX_LAYOUT = 64 * 1024
MAX_LAYOUT_PANES = 64
MAX_LAYOUT_DEPTH = 8
MAX_INSTRUCTIONS = 4000                 # text drawn on top of a pane (a workflow's panel step)
MAX_WINDOWS = 8
MAX_TABS = 20
APP_OPS = ("context", "resend", "get", "close")   # pane_ctl an app may send (resend: all of it again, as a set;
                                                  # get: one of a page's files, answered by a `file` frame)
MAX_EDITS = 1000                        # a pane's edits in one frame (as a patch's ops)
MAX_PENDING = 64                        # a page's files asked for and not yet answered, per pane
MAX_DEPTH = 64                          # how deep a pane's content nests (the node caps it too)
IMAGE_SIDE = 4096                       # an image block's width and height, in px, at most: what the apps draw
NODE_OPS = ("opened", "title", "closed", "close", "direct", "controlled")   # direct: a direct-only pane's paths
                                                                            # (video.md); controlled: who controls it
CODEC = re.compile(r"[a-z0-9]{1,16}")   # a direct-only pane's frames or sound, as the extension says ("mjpeg", "opus")
NUMBER = re.compile(r"[0-9]{1,18}")
NAME = re.compile(r"[a-z0-9][a-z0-9_-]{0,63}")          # an extension's id, and a pane's within it
PAGE_PATH = re.compile(r"[A-Za-z0-9_][A-Za-z0-9_./-]{0,255}")   # a page's file, under its pane (never ..)
IDS = ("thread", "item", "agent", "post", "file")         # what context names by id; and a place in a file:
MAX_PATH, MAX_LINE = 1024, 10_000_000                       # its `path`, `line` and `end` (EXT-16)
CONTROL = re.compile(r"[\x00-\x1f\x7f]")
# a board's gestures pass through as they are: move, rank, open, edit, and create and comment (loupe, 5179 [6070])
INPUTS = ("tap", "submit", "select", "scroll_end", "resize", "move", "rank", "open", "edit", "create",
          "comment")
# a pane's remote control (EXT-58): the pointer, scrolling, keys and pasted text, passed on only while a grant holds,
# a video pane's too
CONTROL_INPUTS = ("pointer", "scroll", "key", "text")
INPUTS = INPUTS + CONTROL_INPUTS
CONTROL_SECONDS = 3600                  # a grant to control a pane lasts at most this long
# a layout's own kinds: core's data, drawn by the apps themselves (loupe, 5179 [5264]); a page by its
# address stays until the spacesheep extension serves pages as panes
NATIVE = ("thread", "project", "terminal", "inbox", "asset", "page", "extensions")   # project: the Project pane (MB-376);
# extensions: the apps' extensions manager, on an extension's marketplace page if `listing` names one (thread 9921)
# an inbox pane's `list`: what it shows, the inbox or Needs you, Machines or Telemetry (James, 5179 [12954]), or your
# pinned posts (MB-624)
LISTS = ("inbox", "needs_you", "machines", "usage", "pinned")


class Refused(Exception):
    """Why a pane or a layout can't be: an HTTP status, a /v1 error code and words."""

    def __init__(self, status: int, code: str, message: str):
        super().__init__(message)
        self.status, self.code, self.message = status, code, message


def iso(t: float) -> str:
    """A time as /v1 gives them (v1/common.iso)."""
    return datetime.fromtimestamp(t, timezone.utc).isoformat(timespec="milliseconds").replace("+00:00", "Z")


def depth(value, limit: int = MAX_DEPTH) -> int:
    """How deep a JSON value nests, counted without recursion, stopping past `limit`."""
    deepest, todo = 0, [(value, 1)]
    while todo:
        v, d = todo.pop()
        if isinstance(v, (dict, list)):
            deepest = max(deepest, d)
            if deepest > limit:
                return deepest
            todo.extend((x, d + 1) for x in (v.values() if isinstance(v, dict) else v))
    return deepest


def compact(value) -> str:
    return json.dumps(value, separators=(",", ":"), sort_keys=True, ensure_ascii=False)


def key_of(extension: str, pane: str, target: dict, machine: str | None = None) -> str:
    """What a pane shows, as its snapshot's key: the same extension, pane and target is the same view,
    whichever device opened it and whenever. A pane that opens on every node (`machines = "all"`, EXT-65) is a view
    of each machine's, so its key has the machine too: a group's members never overwrite each other's."""
    return hashlib.sha256(compact([extension, pane, target, *([machine] if machine else [])]).encode()).hexdigest()[:32]


def clean_context(context) -> dict:
    """What the person is looking at: ids (thr_…, item_…, @handles), and a place in a file (`path`, `line`, `end`:
    a file link's, or a review's line; EXT-16). Nothing else is passed on."""
    if context is None:
        return {}
    if not isinstance(context, dict):
        raise Refused(400, "invalid_request", "context: {thread, item, agent, post, file, path, line, end}")
    out = {}
    for k, v in context.items():
        if k not in IDS:
            continue
        if not isinstance(v, str) or not 0 < len(v) <= 64 or not re.fullmatch(r"@?[A-Za-z0-9_.:-]+", v):
            raise Refused(400, "invalid_request", f"context.{k}: an id, like thr_4815 or MB-321")
        out[k] = v
    if (path := context.get("path")) is not None:
        if not isinstance(path, str) or not 0 < len(path) <= MAX_PATH or CONTROL.search(path):
            raise Refused(400, "invalid_request", f"context.path: a file's path, at most {MAX_PATH} characters")
        out["path"] = path
    for k in ("line", "end"):
        if (v := context.get(k)) is not None:
            if type(v) is not int or not 1 <= v <= MAX_LINE:
                raise Refused(400, "invalid_request", f"context.{k}: a line's number, 1 to {MAX_LINE}")
            out[k] = v
    if ("line" in out or "end" in out) and "path" not in out:
        raise Refused(400, "invalid_request", "context.line: a line of a file: give its path too")
    if "end" in out and out["end"] < out.get("line", 0):
        raise Refused(400, "invalid_request", "context.end: from line to end, so at least line")
    return out


def checked_target(target) -> dict:
    if not isinstance(target, dict):
        raise Refused(400, "invalid_request", "target: an object (a url, an item, …)")
    if len(compact(target)) > MAX_TARGET:
        raise Refused(400, "invalid_request", f"target: at most {MAX_TARGET} bytes")
    return target


def runs_extension(node, extension: str) -> bool:
    """A node on the stream that takes pane.open and runs this extension."""
    return OPEN_KIND in node.kinds and any(e.get("id") == extension and e.get("state") in ("", "running", "ready")
                                           for e in node.extensions)


def running(streams, workspace_id: int, extension: str) -> list[str]:
    """The machines whose node on the stream runs the extension now, by name."""
    return sorted({n.machine for n in list(streams.nodes.values())
                   if n.machine and n.bound and n.workspace_id == workspace_id and runs_extension(n, extension)})


def pick_machine(streams, workspace_id: int, extension: str, machine: str | None) -> str | None:
    """The machine to open it on: the one asked for, if its node runs the extension now; else the first
    (by name) whose node does. None when none does."""
    found = running(streams, workspace_id, extension)
    if machine:
        return machine if machine in found else None
    return found[0] if found else None


def snapshot(conn, member_id: int, key: str) -> dict | None:
    row = conn.execute("SELECT format, title, content, as_of FROM pane_snapshots WHERE member_id = ? AND key = ?",
                       (member_id, key)).fetchone()
    if row is None:
        return None
    return {"format": row["format"], "title": row["title"], "content": db.loads(row["content"], {}), "as_of": row["as_of"]}


def save_snapshot(conn, member_id: int, key: str, fmt: str, title: str | None, content: dict, as_of: float) -> None:
    text = compact(content)
    if len(text) > MAX_CONTENT:
        return                          # the node checks the size; one it let through isn't kept
    conn.execute("""INSERT INTO pane_snapshots (member_id, key, format, title, content, as_of) VALUES (?, ?, ?, ?, ?, ?)
                    ON CONFLICT (member_id, key) DO UPDATE SET format = excluded.format, title = excluded.title,
                    content = excluded.content, as_of = excluded.as_of""",
                 (member_id, key, fmt, title, text, as_of))


def queue(conn, params: dict, machine: str, p, workspace_id: int) -> int:
    t = db.now()
    return conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine, workspace_id,
                                                 created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                        (OPEN_KIND, json.dumps(jobparams.params(OPEN_KIND, params)), p.handle, p.member_id, machine, workspace_id, t, t)).fetchone()[0]


def open_pane(conn, *, p, workspace_id: int, machine: str, extension: str, pane: str, target: dict, context: dict,
              opened_by: int | None = None, sealed: dict | None = None, each: bool = False) -> tuple[int, int, float]:
    """The record and the node's command: (pane id, request id, opened at). At most OPEN_PER_PERSON open
    at once, counted under the transaction's writer lock. `sealed`: a direct-only pane's `sealed_key`,
    `open_id`, `signed`, `device` (its fingerprint, for the audit) and `format` (its catalogue's; None for a
    pane it doesn't know, recorded as video until its node says), checked by the route: the node gets the
    first three, and the job keeps its sealed key only until the pane closes (record_close). `each`: a pane
    that opens on every node (EXT-65), whose snapshot is the machine's own (key_of)."""
    return open_panes(conn, p=p, workspace_id=workspace_id, machines=[machine], extension=extension, pane=pane,
                      target=target, context=context, opened_by=opened_by, sealed=sealed, each=each)[0]


def open_panes(conn, *, p, workspace_id: int, machines: list[str], extension: str, pane: str, target: dict,
               context: dict, opened_by: int | None = None, sealed: dict | None = None,
               each: bool = False) -> list[tuple[int, int, float]]:
    """open_pane on each of `machines` at once (a group, EXT-65), all of them or none: within OPEN_PER_PERSON
    together, in one transaction. Each is an ordinary pane, with its own record, job and audit; each after the first
    has the first as its `group_of`."""
    fmt = (sealed["format"] or VIDEO) if sealed else None
    t = db.now()
    out = []
    with db.transaction(conn):
        if conn.execute("SELECT COUNT(*) FROM panes WHERE member_id = ? AND closed_at IS NULL",
                        (p.member_id,)).fetchone()[0] + len(machines) > OPEN_PER_PERSON:
            more = f": this one opens on {len(machines)} machines" if len(machines) > 1 else ""
            raise Refused(429, "rate_limited", f"at most {OPEN_PER_PERSON} panes open at once{more}: close one")
        for machine in machines:
            key = key_of(extension, pane, target, machine if each else None)
            pid, = conn.execute("""INSERT INTO panes (workspace_id, member_id, opened_by, machine, extension, pane,
                                                      target, key, opened_at, token_id, format, group_of)
                                   VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                                (workspace_id, p.member_id, opened_by, machine, extension, pane, compact(target), key,
                                 t, p.token_id, fmt, out[0][0] if out else None)).fetchone()
            params = {"pane": f"pane_{pid}", "extension": extension, "open": pane, "target": target,
                      "context": context, "viewer": {"person": p.handle}}
            if sealed:
                params |= {k: sealed[k] for k in ("sealed_key", "open_id", "signed")}
            rid = queue(conn, params, machine, p, workspace_id)
            conn.execute("UPDATE panes SET request_id = ? WHERE id = ?", (rid, pid))
            audit.by(conn, p, "pane.opened", f"pane_{pid}", {"machine": machine, "extension": extension, "pane": pane}
                     | ({"format": fmt, "device": sealed["device"]} if sealed else {}), workspace_id)
            out.append((pid, rid, t))
    return out


def record_close(conn, pid: int, reason: str, *, fmt: str | None = None, title: str | None = None,
                 bytes_down: int | None = None, bytes_up: int | None = None) -> None:
    """A pane closed: its record, its job finished (a direct-only pane's without its sealed key), and the
    audit's entry. `bytes_down` and `bytes_up`: what a direct-only pane's paths carried each way, as its node
    counted them (up: a call's mic)."""
    row = conn.execute("SELECT * FROM panes WHERE id = ?", (pid,)).fetchone()
    if row is None or row["closed_at"] is not None:
        return
    t = db.now()
    with db.transaction(conn):
        conn.execute("""UPDATE panes SET closed_at = ?, close_reason = ?, format = COALESCE(?, format),
                        title = COALESCE(?, title), bytes_down = COALESCE(?, bytes_down),
                        bytes_up = COALESCE(?, bytes_up) WHERE id = ?""",
                     (t, reason, fmt, title, bytes_down, bytes_up, pid))
        if row["request_id"]:
            req = conn.execute("SELECT params FROM requests WHERE id = ?", (row["request_id"],)).fetchone()
            kept = {k: v for k, v in (db.loads(req["params"], {}) if req else {}).items() if k != "sealed_key"}
            conn.execute("""UPDATE requests SET params = ?, status = CASE WHEN status IN ('queued', 'running') THEN 'done'
                            ELSE status END, message = COALESCE(message, ?), updated_at = ? WHERE id = ?""",
                         (json.dumps(kept), f"closed: {reason}", t, row["request_id"]))
        audit.record(conn, row["member_id"], "pane.closed", f"pane_{pid}",
                     {"machine": row["machine"], "extension": row["extension"], "pane": row["pane"],
                      "seconds": round(t - row["opened_at"]), "reason": reason}
                     | {k: v for k, v in (("bytes_down", bytes_down), ("bytes_up", bytes_up)) if v is not None},
                     token_kind="app", workspace_id=row["workspace_id"])


def left_open(conn) -> list[dict]:
    """At start: the panes a core before this one had open, with whose they are and what they last showed,
    for their nodes to claim (Relay.restore)."""
    rows = conn.execute("""SELECT p.*, m.handle, s.format AS snap_format, s.content AS snap_content,
                                  s.as_of AS snap_as_of
                           FROM panes p JOIN members m ON m.id = p.member_id
                           LEFT JOIN pane_snapshots s ON s.member_id = p.member_id AND s.key = p.key
                           WHERE p.closed_at IS NULL ORDER BY p.id""").fetchall()
    return [dict(r) for r in rows]


# ---------------------------------------------------------------- content: set and patch


def _block_home(node, bid: str):
    """(the list a block is in, its index), wherever it is: a pane's blocks are a list (docs/dev/panes.md),
    and containers hold theirs in `children` (tabs: each tab's `children`)."""
    if isinstance(node, list):
        for i, child in enumerate(node):
            if isinstance(child, dict) and child.get("id") == bid and "type" in child:
                return node, i
            found = _block_home(child, bid)
            if found is not None:
                return found
        return None
    if isinstance(node, dict):
        for k in ("children", "tabs"):
            found = _block_home(node.get(k) or [], bid)
            if found is not None:
                return found
    return None


def _item_home(content: dict, iid: str):
    items = (content.get("board") or {}).get("items")
    for i, it in enumerate(items or []):
        if isinstance(it, dict) and it.get("id") == iid:
            return items, i
    return None


def _locate(content: dict, path: str):
    """(the container, the key in it) a path names: /b/<id>[/…] a block by its id, /i/<id>[/…] a board's
    item by its id, else a plain JSON pointer from the content's top (/blocks/-, /board/items/-)."""
    parts = [p.replace("~1", "/").replace("~0", "~") for p in path.split("/")[1:]]
    if len(parts) >= 2 and parts[0] in ("b", "i"):
        home = _block_home(content.get("blocks"), parts[1]) if parts[0] == "b" else _item_home(content, parts[1])
        if home is None:
            raise KeyError(path)
        container, key = home
        rest = parts[2:]
    else:
        container, key, rest = content, None, parts
        if not rest:
            raise KeyError(path)
    for part in rest:
        if key is not None:
            container = _step(container, key)
        key = part
    return container, key


def _get(container, key):
    return container[int(key)] if isinstance(container, list) else container[key]


def _put(container, key, value, op: str) -> None:
    if isinstance(container, list):
        if key == "-":
            container.append(value)
        elif op == "replace":
            container[int(key)] = value
        else:
            container.insert(int(key), value)
    elif isinstance(container, dict):
        container[key] = value
    else:
        raise TypeError("not a list or an object")


def _drop(container, key):
    if isinstance(container, list):
        return container.pop(int(key))
    return container.pop(key)


def _step(target, key: str):
    if isinstance(target, list):
        return target[int(key)]
    return target[key]


def apply_patch(content: dict, ops: list) -> None:
    """RFC 6902 on a pane's content (add, replace, remove, move, copy, test), with the protocol's paths by
    id: /b/<block id>[/…] in a blocks pane, /i/<item id>[/…] in a board's (with nothing after the id: the
    block or item itself), else a plain JSON pointer from the top. Raises KeyError, IndexError, TypeError
    or ValueError on one that doesn't apply (some of the patch may have been applied by then: the caller
    drops the snapshot, and a `set` brings it back)."""
    for op in ops:
        kind = op["op"]
        if kind == "test":
            container, key = _locate(content, op["path"])
            if _get(container, key) != op["value"]:
                raise ValueError(f"test failed at {op['path']}")
            continue
        if kind in ("move", "copy"):
            source, skey = _locate(content, op["from"])
            value = _drop(source, skey) if kind == "move" else json.loads(compact(_get(source, skey)))
            container, key = _locate(content, op["path"])
            _put(container, key, value, "add")
            continue
        container, key = _locate(content, op["path"])
        if kind == "remove":
            _drop(container, key)
        else:
            _put(container, key, op["value"], kind)


# ---------------------------------------------------------------- frames


def _id(value) -> int | None:
    if isinstance(value, str) and value.startswith("pane_") and NUMBER.fullmatch(value[5:]):
        return int(value[5:])
    return None


def _seq(value) -> bool:
    return type(value) is int and 0 <= value <= numbers.MAX_WHOLE


def _side(value) -> bool:
    return type(value) in (int, float) and 1 <= value <= IMAGE_SIDE


def _images_ok(value) -> bool:
    """Every image block in a pane's blocks (or a patch's values) is 1 to 4096 px wide and high, as the apps
    draw them: a width of 5e18 trapped in the apps' image cache (iobugs, thread 7376)."""
    todo = [value]
    while todo:
        v = todo.pop()
        if isinstance(v, dict):
            if v.get("type") == "image" and not all(_side(v[k]) for k in ("width", "height") if k in v):
                return False
            todo.extend(v.values())
        elif isinstance(v, list):
            todo.extend(v)
    return True


def _sizes_ok(ops: list) -> bool:
    """A patch's images, whole (`add /b/x/children/-`) or a size alone (`replace /b/img/width`: only an image
    block has one)."""
    for o in ops:
        if o["op"] == "remove":
            continue
        if o["path"].startswith(("/b/", "/blocks/")) and o["path"].rsplit("/", 1)[1] in ("width", "height") \
                and not _side(o["value"]):
            return False
        if not _images_ok(o["value"]):
            return False
    return True


def _patch_ok(ops) -> bool:
    """add, replace and remove only, as the node lets through (panenode, 5179 [5249]): a patch with
    anything else is dropped whole. Each has a path, and add and replace a value."""
    return isinstance(ops, list) and 0 < len(ops) <= 1000 and all(
        isinstance(o, dict) and o.get("op") in ("add", "replace", "remove") and isinstance(o.get("path"), str)
        and o["path"].startswith("/") and (o["op"] == "remove" or "value" in o) for o in ops)


def _video(value) -> dict | None:
    """What a video pane's frames are, as its node says in `opened` (docs/dev/video.md): only those fields,
    checked. None for one that isn't well formed."""
    if not isinstance(value, dict):
        return None
    codec, width, height, fps = (value.get(k) for k in ("codec", "width", "height", "fps"))
    if not isinstance(codec, str) or not CODEC.fullmatch(codec) \
            or not all(type(v) is int and 1 <= v <= 0xFFFF for v in (width, height)) \
            or type(fps) not in (int, float) or not 0 < fps <= 1000:
        return None                           # a frame's header has them as u16s
    out = {"codec": codec, "width": width, "height": height, "fps": fps}
    if value.get("audio") is not None:        # its sound, when it has some (video.md, "Sound")
        if (audio := _audio(value["audio"])) is None:
            return None
        out["audio"] = audio
    return out


def _audio(value) -> dict | None:
    """Sound on a direct path, as a node says it is (a video pane's `audio`, each way of a call's): only
    `codec`, `rate` and `channels`, checked. None for one that isn't well formed."""
    if not isinstance(value, dict):
        return None
    codec, rate, channels = (value.get(k) for k in ("codec", "rate", "channels"))
    if not isinstance(codec, str) or not CODEC.fullmatch(codec) or type(rate) is not int or not 8000 <= rate <= 96000 \
            or type(channels) is not int or channels not in (1, 2):
        return None
    return {"codec": codec, "rate": rate, "channels": channels}


def _call(value) -> dict | None:
    """A call pane's sound, as its node says in `opened` (docs/dev/call.md): what it sends (`down`) and what it
    wants from the mic (`up`), both required. None for one that isn't well formed."""
    if not isinstance(value, dict):
        return None
    down, up = _audio(value.get("down")), _audio(value.get("up"))
    return {"down": down, "up": up} if down and up else None


def typed(blocks: list) -> bool:
    """A set's blocks as blocks.proto's, in protobuf's JSON (an extension on the typed protocol, TYPES-9), not today's
    block dicts: none of them says its `type`."""
    return bool(blocks) and all(isinstance(b, dict) and "type" not in b for b in blocks)


def typed_content(content: dict):
    """A pane's content (blocks.proto's blocks, or a board) as panes.proto's PaneContent, held to its rules; None for
    one that isn't. A field this core doesn't know is skipped."""
    import protovalidate
    from google.protobuf import json_format

    from pointman.v1 import panes_pb2

    try:
        out = json_format.ParseDict(content, panes_pb2.PaneContent(), ignore_unknown_fields=True)
        protovalidate.validate(out)
    except (json_format.ParseError, protovalidate.ValidationError, TypeError, ValueError, AttributeError):
        return None
    return out


def typed_edits(edits: list) -> list | None:
    """A pane's edits as panes.proto's PaneEdits, each held to its rules; None if any isn't one."""
    import protovalidate
    from google.protobuf import json_format

    from pointman.v1 import panes_pb2

    out = []
    try:
        for e in edits:
            if not isinstance(e, dict):
                return None
            # one of a kind this core doesn't know is passed on (lists stay open), but can't apply to its snapshot
            edit = json_format.ParseDict(e, panes_pb2.PaneEdit(), ignore_unknown_fields=True)
            protovalidate.validate(edit)
            out.append(edit)
    except (json_format.ParseError, protovalidate.ValidationError, TypeError, ValueError, AttributeError):
        return None
    return out


def edited(content: dict, edits: list) -> dict:
    """A typed pane's content with its edits applied, all or none (typed/pane_edits.py, as the node and the apps apply
    them); ValueError if they don't apply."""
    from google.protobuf import json_format

    from ..typed import pane_edits

    now, changes = typed_content(content), typed_edits(edits)
    if now is None or changes is None:
        raise ValueError("not a typed pane's content and edits")
    new = pane_edits.apply(now, changes)
    out = json_format.MessageToDict(new)
    return {"board": out["board"]} if new.HasField("board") else {"blocks": out.get("blocks", [])}


def frame(msg: dict, side: str) -> tuple[int, dict] | None:
    """A `pane` or `pane_ctl` frame as core passes it on: only its own fields, checked; None for one that
    isn't well formed, or an op this side doesn't send ("app" or "node")."""
    pid = _id(msg.get("id"))
    if pid is None:
        return None
    if msg.get("t") == "pane":
        op, seq = msg.get("op"), msg.get("seq")
        if not _seq(seq):
            return None
        out = {"t": "pane", "id": msg["id"], "seq": seq, "op": op}
        if side == "app":
            event = msg.get("event")
            if op != "input" or not isinstance(event, dict) or event.get("kind") not in INPUTS:
                return None
            out["event"] = event
        elif op == "set":
            fmt = next((f for f in KEPT if f in msg), None)
            if fmt is None or not isinstance(msg[fmt], list if fmt == "blocks" else dict) or depth(msg[fmt]) > MAX_DEPTH \
                    or fmt == "blocks" and not _images_ok(msg[fmt]):
                return None                   # blocks: a list of them; a board: its object; never too deep
            if fmt == "blocks" and typed(msg["blocks"]) and typed_content({"blocks": msg["blocks"]}) is None:
                return None                   # blocks.proto's, that don't read as them or break their rules
            out[fmt] = msg[fmt]
        elif op == "edit":                    # a typed pane's changes (panes.proto's PaneEdit; TYPES-9)
            edits = msg.get("edits")
            if not isinstance(edits, list) or not 0 < len(edits) <= MAX_EDITS or depth(edits) > MAX_DEPTH \
                    or typed_edits(edits) is None:
                return None
            out["edits"] = edits
        elif op == "patch":
            if not _patch_ok(msg.get("patch")) or depth(msg["patch"]) > MAX_DEPTH or not _sizes_ok(msg["patch"]):
                return None
            out["patch"] = msg["patch"]
        elif op == "refused":
            if not _seq(msg.get("input")):
                return None
            out.update(input=msg["input"], reason=str(msg.get("reason") or "")[:200])
        elif op == "file":                    # a page's file, for the app that asked (5179 [5267])
            req, path, status, kind, data = (msg.get(k) for k in ("req", "path", "status", "type", "data"))
            if not _seq(req) or not isinstance(path, str) or not PAGE_PATH.fullmatch(path) or ".." in path.split("/") \
                    or type(status) is not int or not 100 <= status <= 599 or not isinstance(data, str) \
                    or not isinstance(kind, str) or not re.fullmatch(r"[\w.+-]+/[\w.+-]+(; ?charset=[\w-]+)?", kind):
                return None
            part, last = msg.get("part", 0), msg.get("last", True)    # a file over 1 MiB comes in parts, in order
            if not _seq(part) or not isinstance(last, bool):
                return None
            out.update(req=req, path=path, status=status, type=kind, data=data, part=part, last=last)
        else:
            return None
        return pid, out
    if msg.get("t") != "pane_ctl":
        return None
    op = msg.get("op")
    if op not in (APP_OPS if side == "app" else NODE_OPS):
        return None
    out = {"t": "pane_ctl", "id": msg["id"], "op": op}
    if op == "opened":
        if msg.get("format") not in FORMATS:
            return None
        out["format"] = msg["format"]
        if msg["format"] == "page":           # which of its files the app loads (loupe, 5179 [5231])
            path = msg.get("path")
            if not isinstance(path, str) or not PAGE_PATH.fullmatch(path) or ".." in path.split("/"):
                return None
            out["path"] = path
        if msg["format"] == VIDEO:            # its frames
            if (video := _video(msg.get("video"))) is None:
                return None
            out["video"] = video
        if msg["format"] == CALL:             # its sound, each way
            if (call := _call(msg.get("call"))) is None:
                return None
            out["call"] = call
        if msg["format"] in DIRECT_ONLY:      # where the app reaches the node for them
            if (direct := terminals._direct(msg.get("direct"))) is not None:
                out["direct"] = direct
    if op == "direct":                        # a direct-only pane's path attached or gone (on), where it is now (direct)
        if isinstance(msg.get("on"), bool):
            out["on"] = msg["on"]
        if (direct := terminals._direct(msg.get("direct"))) is not None:
            out["direct"] = direct
        if "on" not in out and "direct" not in out:
            return None
    if op in ("opened", "title"):
        out["title"] = str(msg.get("title") or "")[:200]
    if op == "context":
        try:
            out["context"] = clean_context(msg.get("context"))
        except Refused:
            return None
    if op == "get":
        path, req = msg.get("path"), msg.get("req")
        if not _seq(req) or not isinstance(path, str) or not PAGE_PATH.fullmatch(path) or ".." in path.split("/"):
            return None
        out.update(path=path, req=req)
    if op in ("close", "closed"):
        out["reason"] = str(msg.get("reason") or "")[:200]
    if op == "controlled":                    # who controls the pane now, until when, or why nobody does
        until, by = msg.get("until"), msg.get("by")
        if until is not None and (type(until) is not int or not 0 < until < 1 << 40):
            return None
        if by is not None and (not isinstance(by, dict) or not all(isinstance(by.get(k), str) and len(by[k]) <= 64
                                                                   for k in ("person", "device"))):
            return None
        out.update(until=until, by={"person": by["person"], "device": by["device"]} if by else None)
        if msg.get("reason"):
            out["reason"] = str(msg["reason"])[:200]
    if op == "closed":                        # a direct-only pane's bytes on its paths: recorded, not passed on
        for k in ("bytes_down", "bytes_up"):
            v = msg.get(k)
            if type(v) is int and 0 <= v < 1 << 62:
                out[k] = v
    return pid, out


@dataclass
class Live:
    """A pane open now, as the relay holds it."""
    id: int
    member_id: int
    machine: str
    request_id: int
    key: str
    opened: float                     # monotonic, as are the others
    seen: float                       # the last frame, either way
    node: str | None = None           # the node stream (its connection id) that was sent pane.open
    apps_left: float | None = None    # when the person's last app left the stream
    format: str | None = None
    title: str | None = None
    content: dict | None = None       # a blocks or board pane's content now: its snapshot
    dirty: bool = False               # changed since it was last saved
    saved: bool = False               # its first content has been saved
    up: dict = field(default_factory=dict)    # each app connection's last seq: older ones are dropped
    up_next: int = 0                  # core numbers inputs to the node itself: two apps each count from 0
    down: int = -1                    # the node's last seq
    asked: dict = field(default_factory=dict)   # core's req for a page's file -> (the asking app, its own req)
    asked_next: int = 0
    as_of: float = field(default_factory=db.now)
    token_id: int | None = None       # the app token that opened it: its panes_held says if it still shows it
    extension: str = ""               # what it is, for its timing (otel.pane_filled) and its node's claim
    pane: str = ""
    filled: bool = False              # its first content has reached core
    person: str = ""                  # whose it is, by handle: a claim names them
    away: float | None = None         # its node left (or core restarted) then: it waits RESUME_SECONDS for a claim
    away_reason: str = "node_gone"    # what it closes as if nobody claims it
    direct_only: bool = False         # opened with a sealed key, as a video or call pane: no frame of it goes through core
    expects: str | None = None        # which of DIRECT_ONLY its node must open it as (None: either, for a pane
                                      # the catalogue doesn't know, until its `opened` says)
    direct: bool = False              # a direct-only pane with a path attached: never idle here, its frames being elsewhere
    bytes_down: int | None = None     # a direct-only pane's, as its node's `closed` counted them
    bytes_up: int | None = None       # a call pane's mic, likewise
    controlled_until: int | None = None   # someone controls it until then (unix seconds), as its node says (EXT-58)
    group_of: int | None = None       # a group's member (EXT-65): its first pane, whose close by its person closes it


class Relay:
    """Panes open now and the streams they're between: an input from any of the person's apps goes to
    the node that holds the pane, and each frame from that node to all of the person's apps. In this
    process's memory only, as terminals.Relay is."""

    def __init__(self, streams, db_path):
        self.streams = streams
        self.db_path = db_path
        self.live: dict[int, Live] = {}
        self.taken: dict[int, str] = {}       # pane.open sent to a node before its pane was added
        self.counting: dict[int, tuple[str, float]] = {}   # direct-only panes core closed: their node, and when
        self.lock = threading.Lock()
        self.loop: asyncio.AbstractEventLoop | None = None
        self.restored = asyncio.Event()       # what the last core left open is back (run): claims wait for it

    def add(self, pid: int, member_id: int, machine: str, request_id: int, key: str, token_id: int | None = None,
            extension: str = "", pane: str = "", person: str = "", direct_only: bool = False,
            expects: str | None = None, group_of: int | None = None) -> None:
        now = time.monotonic()
        with self.lock:
            self.live[pid] = Live(pid, member_id, machine, request_id, key, now, now, node=self.taken.pop(pid, None),
                                  token_id=token_id, extension=extension, pane=pane, person=person,
                                  direct_only=direct_only, expects=expects, group_of=group_of)

    def restore(self, rows: list[dict]) -> None:
        """At start (run): the panes the last core had open wait for their nodes' claims, as if each node had
        just left, and close as `core restarted` if none comes."""
        now, wall = time.monotonic(), db.now()
        apps = {a.member_id for a in list(self.streams.apps.values())}
        with self.lock:
            for r in rows:
                content = db.loads(r["snap_content"], None) if r["snap_format"] in KEPT else None
                self.live[r["id"]] = Live(
                    r["id"], r["member_id"], r["machine"], r["request_id"] or 0, r["key"],
                    opened=now - max(0.0, wall - r["opened_at"]), seen=now, token_id=r["token_id"],
                    extension=r["extension"], pane=r["pane"], person=r["handle"], format=r["format"] or r["snap_format"],
                    title=r["title"], content=content, saved=content is not None, filled=True,
                    as_of=r["snap_as_of"] or wall, apps_left=None if r["member_id"] in apps else now,
                    away=now, away_reason="core restarted", direct_only=r["format"] in DIRECT_ONLY,
                    expects=r["format"] if r["format"] in DIRECT_ONLY else None, group_of=r["group_of"])

    def took(self, params: dict, conn_id: str) -> None:
        """A node stream was sent pane.open: that node holds the pane now."""
        pid = _id(params.get("pane"))
        if pid is None:
            return
        with self.lock:
            if pid in self.live:
                self.live[pid].node = conn_id
            else:
                self.taken[pid] = conn_id

    def _apps(self, member_id: int) -> list:
        return [a for a in list(self.streams.apps.values()) if a.member_id == member_id]

    async def _to_apps(self, p: Live, out: dict) -> None:
        for a in self._apps(p.member_id):
            if a.send is not None:
                await a.send(out)

    async def _to_node(self, p: Live, out: dict) -> None:
        node = self.streams.nodes.get(p.node) if p.node else None
        if node is not None and node.send is not None:
            await node.send(out)

    async def from_app(self, app, msg: dict) -> None:
        got = frame(msg, "app")
        if got is None:
            return
        p = self.live.get(got[0])
        if p is None or app.member_id != p.member_id:
            # not one core holds for this person: closed while the app was away, core restarted, or never
            # theirs. Said, so the app reopens it rather than showing it frozen (the same answer either way)
            if app.send is not None and got[1].get("op") != "close":
                await app.send({"t": "pane_ctl", "id": got[1]["id"], "op": "closed", "reason": "gone"})
            elif got[1].get("op") == "close":     # a group's first, gone already (its node away): its members go now
                await self.close_group(got[0], app.member_id, got[1]["reason"] or "closed in the app")
            return
        out = got[1]
        control = out["t"] == "pane" and out["event"].get("kind") in CONTROL_INPUTS
        if control and not (p.controlled_until or 0) > time.time():
            return                            # remote control's input, with no grant holding (the node drops it too)
        if p.direct_only and out["t"] == "pane" and not control:
            return                            # a direct-only pane's frames go on its direct paths only (video.md),
                                              # but for remote control's input
        if p.away is not None:                # its node is away for now: held, not passed on (a resend follows its claim)
            if out.get("op") == "close":
                reason = out["reason"] or "closed in the app"
                await self.close(p, reason, apps={**out, "op": "closed", "reason": reason})
                await self.close_group(p.id, p.member_id, reason)
            return
        if out["t"] == "pane":
            if out["seq"] <= p.up.get(app.conn_id, -1):
                return                    # seen already from this app (a replay)
            p.up[app.conn_id] = out["seq"]
            out["seq"], p.up_next = p.up_next, p.up_next + 1   # one count for the node, whichever app sent it
        if out.get("op") == "get":            # numbered by core, so the file goes back to this app alone
            if len(p.asked) >= MAX_PENDING:
                return                        # too many waiting: refused, not passed on (the app asks again)
            p.asked[p.asked_next] = (app.conn_id, out["req"])
            out["req"], p.asked_next = p.asked_next, p.asked_next + 1
        p.seen = time.monotonic()
        await self._to_node(p, out)
        if out.get("op") == "close":
            reason = out["reason"] or "closed in the app"
            await self.close(p, reason, apps={**out, "op": "closed", "reason": reason})
            await self.close_group(p.id, p.member_id, reason)

    async def from_node(self, node, msg: dict) -> None:
        if msg.get("t") == "pane_ctl" and msg.get("op") == "resume":
            await self.resume(node, msg.get("panes"))
            return
        got = frame(msg, "node")
        p = self.live.get(got[0]) if got else None
        if p is None and got and got[1]["op"] == "closed" and ("bytes_down" in got[1] or "bytes_up" in got[1]):
            await self._counted(node, got[0], got[1].get("bytes_down"), got[1].get("bytes_up"))
            return
        if p is None or p.node != node.conn_id:
            return                        # not a pane this node holds: dropped
        out = got[1]
        if p.direct_only and out["t"] == "pane":
            return                        # a direct-only pane's frames go on its direct paths only (video.md)
        if out["op"] == "controlled":     # kept, so a pane.controlled tells the person's apps (the banner)
            self._controlled(p, out)
        if out["t"] == "pane":
            if out["seq"] <= p.down:
                return
            p.down = out["seq"]
            if out["op"] == "file":
                asker = p.asked.pop(out["req"], None) if out["last"] else p.asked.get(out["req"])
                app = self.streams.apps.get(asker[0]) if asker else None
                if app is not None and app.send is not None and app.member_id == p.member_id:
                    await app.send({**out, "req": asker[1]})
                return
            if not self._keep(p, out):
                return                    # content that doesn't fit, or a patch for none: not passed on
        elif out["op"] == "opened":
            # a direct-only pane opens with its sealed key and signature, as the format it was opened as (either,
            # for one the catalogue doesn't know), and nothing else opens as one
            fmt = out["format"]
            if p.direct_only:
                why = None if fmt == p.expects or (p.expects is None and fmt in DIRECT_ONLY) \
                    else f"opened as a {p.expects or 'video or call'} pane"
            else:
                why = f"not opened as a {fmt} pane" if fmt in DIRECT_ONLY else None
            if why:
                ctl = {"t": "pane_ctl", "id": out["id"], "op": "close", "reason": why}
                await self.close(p, why, node=ctl, apps={**ctl, "op": "closed"})
                return
            if p.direct_only and p.expects is None:     # one the catalogue doesn't know: as its node says
                p.expects = fmt
                if fmt != VIDEO:
                    self._format_soon(p)
            p.format, p.title = out["format"], out["title"]
            if p.format in ("page", *DIRECT_ONLY):
                self._filled(p)               # a page's files come as it asks for them, a direct one's frames elsewhere
        elif out["op"] == "title":
            p.title = out["title"]
        elif out["op"] == "direct":
            if not p.direct_only:
                return                        # only a direct-only pane has paths of its own
            if "on" in out:
                p.direct = out["on"]
        elif out["op"] == "closed":
            counts = out.pop("bytes_down", None), out.pop("bytes_up", None)   # the node's, recorded, not passed on
            if p.direct_only:
                p.bytes_down, p.bytes_up = counts
        p.seen = time.monotonic()
        await self._to_apps(p, out)
        if out.get("op") in ("closed", "close"):
            await self.close(p, out["reason"] or "closed on the node")

    def _filled(self, p: Live) -> None:
        """The pane's first content reached core: how long after its open, once (otel's pointman.pane.ready)."""
        if p.filled:
            return
        p.filled = True
        seconds = time.monotonic() - p.opened
        otel.pane_filled(p.extension, p.pane, seconds)
        log.info("pane pane_%d (%s %s) on %s: first content after %d ms", p.id, p.extension, p.pane, p.machine,
                 round(seconds * 1000))

    def _keep(self, p: Live, out: dict) -> bool:
        """The node's content, as core keeps it for the snapshot. False for one to drop."""
        if out["op"] == "set":
            fmt = "blocks" if "blocks" in out else "board"
            content = {fmt: out[fmt]}
            if len(compact(content)) > MAX_CONTENT:
                return False
            first = not p.saved
            p.format, p.content, p.as_of = p.format or fmt, content, db.now()
            self._filled(p)
            if first:                         # saved at once, so the next open draws it straight away
                p.dirty, p.saved = False, True
                self._save_soon(p)
            else:                             # a pane that sets often (a clock) is saved by the sweep
                p.dirty = True
            return True
        if out["op"] == "edit":
            if p.content is None:
                return False
            try:
                p.content = edited(p.content, out["edits"])
                if len(compact(p.content)) > MAX_CONTENT:
                    raise ValueError("too big")
            except ValueError:
                log.info("pane pane_%d: edits didn't apply to its snapshot; it waits for the next set", p.id)
                p.content = None          # a set brings it back
                return True               # the node checked them: the apps may still take them
            p.dirty, p.as_of = True, db.now()
            return True
        if out["op"] == "patch":
            if p.content is None:
                return False
            try:
                apply_patch(p.content, out["patch"])
                if depth(p.content) > MAX_DEPTH:
                    raise ValueError("too deep")
            except (KeyError, IndexError, TypeError, ValueError, RecursionError):
                log.info("pane pane_%d: a patch didn't apply to its snapshot; it waits for the next set", p.id)
                p.content = None          # a set brings it back
                return True               # the node checked it: the apps may still take it
            p.dirty, p.as_of = True, db.now()
        return True

    def _save_soon(self, p: Live) -> None:
        if self.loop is None or p.content is None:
            return
        content, fmt, title, as_of = json.loads(compact(p.content)), p.format or "blocks", p.title, p.as_of
        task = asyncio.ensure_future(asyncio.to_thread(self._save, p.member_id, p.key, fmt, title, content, as_of))
        task.add_done_callback(lambda f: f.cancelled() or f.exception() is None or log.error(
            "pane pane_%d: saving its snapshot failed: %s", p.id, f.exception()))

    def _save(self, member_id: int, key: str, fmt: str, title: str | None, content: dict, as_of: float) -> None:
        conn = db.connect(self.db_path)
        try:
            save_snapshot(conn, member_id, key, fmt, title, content, as_of)
        finally:
            conn.close()

    async def control(self, p: Live, signed: dict | None) -> bool:
        """A grant to control the pane (`signed`, checked by the route), or its end (None), passed to its node:
        False when no node holds it now. The node checks the grant again, and says who controls it."""
        node = self.streams.nodes.get(p.node) if p.node else None
        if node is None or node.send is None or p.away is not None:
            return False
        await node.send({"t": "pane_ctl", "id": f"pane_{p.id}", "op": "control", "signed": signed})
        return True

    def _controlled(self, p: Live, out: dict) -> None:
        """Its node says who controls the pane now: kept on its row, which tells the person's apps (pane.controlled),
        so the Mac being controlled shows it."""
        p.controlled_until = out["until"]
        control = {"machine": p.machine, "extension": p.extension, "pane": f"pane_{p.id}", "by": out["by"],
                   "until": out["until"], "reason": out.get("reason")}
        self._control_soon(p.id, control)

    def _control_soon(self, pid: int, control: dict) -> None:
        if self.loop is None:
            return
        task = asyncio.ensure_future(asyncio.to_thread(self._set_control, pid, control))
        task.add_done_callback(lambda f: f.cancelled() or f.exception() is None or log.error(
            "pane pane_%d: recording who controls it failed: %s", pid, f.exception()))

    def _set_control(self, pid: int, control: dict) -> None:
        conn = db.connect(self.db_path)
        try:
            with db.transaction(conn):
                conn.execute("UPDATE panes SET control = ? WHERE id = ?", (db.dumps(control), pid))
        finally:
            conn.close()

    async def close(self, p: Live, reason: str, *, node: dict | None = None, apps: dict | None = None) -> None:
        """Closed: whoever hasn't heard is told (node, apps: the frames to send), and it's recorded, with
        its snapshot saved as it last was."""
        if self.live.pop(p.id, None) is None:
            return
        if p.controlled_until is not None:        # nobody controls a closed pane: the banner goes too
            p.controlled_until = None
            self._control_soon(p.id, {"machine": p.machine, "extension": p.extension, "pane": f"pane_{p.id}",
                                      "by": None, "until": None, "reason": "the pane closed"})
        if p.direct_only and p.node and p.bytes_down is None and p.bytes_up is None:
            self.counting[p.id] = (p.node, time.monotonic())    # its node's `closed` brings the counts after
        if p.dirty:
            self._save_soon(p)
        recorded = asyncio.ensure_future(asyncio.to_thread(self._record, p.id, reason, p.format, p.title, p.bytes_down,
                                                           p.bytes_up))
        recorded.add_done_callback(lambda f: f.cancelled() or f.exception() is None or log.error(
            "pane pane_%d: recording its close failed: %s", p.id, f.exception()))
        if node:
            await self._to_node(p, node)
        if apps:
            await self._to_apps(p, apps)
        try:
            await asyncio.shield(recorded)
        except Exception:  # noqa: BLE001 - the record failing mustn't keep a pane open (logged above)
            pass
        log.info("pane pane_%d on %s closed: %s", p.id, p.machine, reason)

    async def close_group(self, first: int, member_id: int, reason: str) -> None:
        """A group's first pane closed by its person (EXT-65): each of its members still open closes with it, told to
        its node and the apps as one close is. Only its person's close comes here, never its node's going: closing a
        member alone, or the first's node going away, closes nothing else (waterfall, thread 17979 [18915])."""
        for m in [m for m in list(self.live.values()) if m.group_of == first and m.member_id == member_id]:
            ctl = {"t": "pane_ctl", "id": f"pane_{m.id}", "op": "close", "reason": reason}
            await self.close(m, reason, node=ctl, apps={**ctl, "op": "closed"})

    def _record(self, pid: int, reason: str, fmt: str | None, title: str | None, bytes_down: int | None = None,
                bytes_up: int | None = None) -> None:
        conn = db.connect(self.db_path)
        try:
            record_close(conn, pid, reason, fmt=fmt, title=title, bytes_down=bytes_down, bytes_up=bytes_up)
        finally:
            conn.close()

    def _format_soon(self, p: Live) -> None:
        """A direct-only pane the catalogue doesn't know, recorded as video at its open: what its node opened it
        as, so a core after this one restores it as that."""
        if self.loop is None:
            return
        task = asyncio.ensure_future(asyncio.to_thread(self._set_format, p.id, p.expects))
        task.add_done_callback(lambda f: f.cancelled() or f.exception() is None or log.error(
            "pane pane_%d: recording its format failed: %s", p.id, f.exception()))

    def _set_format(self, pid: int, fmt: str) -> None:
        conn = db.connect(self.db_path)
        try:
            conn.execute("UPDATE panes SET format = ? WHERE id = ? AND closed_at IS NULL", (fmt, pid))
        finally:
            conn.close()

    async def _counted(self, node, pid: int, bytes_down: int | None, bytes_up: int | None) -> None:
        """A direct-only pane core closed (its app or core asked), and its node's `closed` came after with the bytes
        its paths carried (video.md, call.md): recorded, if that's the node that held it."""
        held = self.counting.pop(pid, None)
        if held is None or held[0] != node.conn_id:
            return
        await asyncio.to_thread(self._count, pid, bytes_down, bytes_up)

    def _count(self, pid: int, bytes_down: int | None, bytes_up: int | None) -> None:
        conn = db.connect(self.db_path)
        try:
            conn.execute("""UPDATE panes SET bytes_down = ?, bytes_up = ?
                            WHERE id = ? AND bytes_down IS NULL AND bytes_up IS NULL""", (bytes_down, bytes_up, pid))
        finally:
            conn.close()

    def ended(self, pid: int, reason: str) -> None:
        """From a request's thread: the node finished the pane's job without saying so on the stream."""
        p = self.live.get(pid)
        if p is None or self.loop is None:
            return
        ctl = {"t": "pane_ctl", "id": f"pane_{pid}", "op": "closed", "reason": reason}
        self.loop.call_soon_threadsafe(lambda: asyncio.ensure_future(self.close(p, reason, apps=ctl)))

    async def node_gone(self, conn_id: str) -> None:
        """A node's stream dropped: its panes wait RESUME_SECONDS for it to come back and claim them, and their
        apps aren't told unless it doesn't (sweep_once)."""
        now = time.monotonic()
        for p in list(self.live.values()):
            if p.node == conn_id:
                p.node, p.away, p.away_reason, p.direct = None, now, "node_gone", False

    def node_back(self, node) -> None:
        """A node said hello: its machine's panes that were waiting are claimed within CLAIM_SECONDS (a node
        that never sends resume), or close."""
        if self.loop is None or not node.machine:
            return
        back = time.monotonic()
        self.loop.call_later(CLAIM_SECONDS, lambda: asyncio.ensure_future(self._unclaimed(node.machine, back)))

    async def _unclaimed(self, machine: str, before: float) -> None:
        """Its machine's node is back and didn't claim these, away since before then: closed."""
        for p in [p for p in list(self.live.values())
                  if p.machine == machine and p.away is not None and p.away <= before]:
            await self._lost(p)

    async def _lost(self, p: Live) -> None:
        """Nobody claimed it: closed, its apps keeping what it last showed."""
        ctl = {"t": "pane_ctl", "id": f"pane_{p.id}", "op": "closed", "reason": p.away_reason}
        if p.content is not None:
            ctl["as_of"] = iso(p.as_of)
        await self.close(p, p.away_reason, apps=ctl)

    def _claimed(self, node, claim) -> Live | None:
        """The pane a node's claim names, if it's that machine's, as the same extension's pane with the same
        target and person."""
        if not isinstance(claim, dict) or not node.bound or not node.machine or OPEN_KIND not in node.kinds:
            return None
        p = self.live.get(_id(claim.get("id")))
        target = claim.get("target")
        if p is None or p.machine != node.machine or not isinstance(target, dict):
            return None
        if claim.get("extension") != p.extension or claim.get("open") != p.pane or claim.get("person") != p.person:
            return None
        try:                                  # a group's member (EXT-65) has its machine in its key
            keys = (key_of(p.extension, p.pane, target), key_of(p.extension, p.pane, target, p.machine))
        except (TypeError, ValueError, RecursionError):
            return None
        return p if p.key in keys else None

    async def resume(self, node, claims) -> None:
        """A node back on the stream names the panes it still has open (`pane_ctl resume`, straight after its
        hello). Each one core holds for that machine, as the same extension's pane with the same target and
        person, is that node's again, and the node is asked for its content afresh (resend: its frames while
        away were dropped); any other gets `close`. The machine's waiting panes it didn't name close."""
        if not isinstance(claims, list):
            return
        try:                                  # a node back straight after core's start: its panes first
            await asyncio.wait_for(self.restored.wait(), CLAIM_SECONDS)
        except asyncio.TimeoutError:
            pass
        now = time.monotonic()
        for claim in claims[:MAX_CLAIMS]:
            p = self._claimed(node, claim)
            if p is None:
                if isinstance(claim, dict) and _id(claim.get("id")) is not None:
                    await node.send({"t": "pane_ctl", "id": claim["id"], "op": "close", "reason": "not held"})
                continue
            p.node, p.away, p.seen = node.conn_id, None, now     # its own count goes on: the apps drop any seq
                                                                 # not above the last they had (loupe, 6216 [6315])
            up = claim.get("up")                  # the last input seq it had: core counts on from there
            if _seq(up):
                p.up_next = max(p.up_next, up + 1)
            log.info("pane pane_%d on %s: claimed again by %s", p.id, p.machine, node.name)
            if not p.direct_only:                 # a direct-only pane's content never comes through core
                await node.send({"t": "pane_ctl", "id": f"pane_{p.id}", "op": "resend"})
        await self._unclaimed(node.machine, now)

    async def held(self, app, msg: dict) -> None:
        """An app's `panes_held` (loupe, thread 5179 [6170]): the panes it shows now, sent once per stream
        connection when no open is under way. Its token's other open panes are ones it lost (a force-quit or
        a crash, back within APP_GRACE_SECONDS, or an open whose answer never reached it): closed. Any opened
        in the last HELD_GRACE seconds are spared, as their open may have crossed the list on its way. A group's
        first it leaves out is one it closed: its members close too (EXT-65), listed or not."""
        ids = msg.get("ids")
        if app.token_id is None or not isinstance(ids, list):
            return
        keep = {pid for pid in (_id(x) for x in ids[:OPEN_PER_PERSON * 2]) if pid is not None}
        now = time.monotonic()
        for p in [p for p in list(self.live.values())
                  if p.token_id == app.token_id and p.id not in keep and now - p.opened >= HELD_GRACE]:
            ctl = {"t": "pane_ctl", "id": f"pane_{p.id}", "op": "close", "reason": "app let go"}
            await self.close(p, "app let go", node=ctl)
            await self.close_group(p.id, p.member_id, "app let go")

    def app_left(self, member_id: int) -> None:
        """One of a person's app streams closed: with none left, their panes close soon."""
        if not self._apps(member_id):
            now = time.monotonic()
            for p in list(self.live.values()):
                if p.member_id == member_id and p.apps_left is None:
                    p.apps_left = now

    def app_back(self, member_id: int) -> None:
        for p in list(self.live.values()):
            if p.member_id == member_id:
                p.apps_left = None

    async def sweep_once(self) -> None:
        now = time.monotonic()
        for pid, (_, at) in list(self.counting.items()):
            if now - at >= COUNT_SECONDS:
                self.counting.pop(pid, None)
        for p in list(self.live.values()):
            ctl = {"t": "pane_ctl", "id": f"pane_{p.id}", "op": "close"}
            if p.away is not None and now - p.away >= RESUME_SECONDS:
                await self._lost(p)
            elif (idle := not p.direct and now - p.seen >= IDLE_SECONDS) or now - p.opened >= MAX_SECONDS:
                why = "idle" if idle else "too long"      # a direct pane's frames never reach core
                await self.close(p, why, node={**ctl, "reason": why}, apps={**ctl, "op": "closed", "reason": why})
            elif p.apps_left is not None and now - p.apps_left >= APP_GRACE_SECONDS:
                await self.close(p, "app gone", node={**ctl, "reason": "app gone"})
            elif p.node is None and p.away is None and now - p.opened >= UNTAKEN_SECONDS:
                await self.close(p, "no node took it", apps={**ctl, "op": "closed", "reason": "no node took it"})
            elif p.dirty:
                p.dirty = False
                self._save_soon(p)

    async def run(self, changes) -> None:
        """For core's whole life (app.py's lifespan): what a core before this one left open waits for its
        nodes' claims; then idle panes, unclaimed ones and those whose person's apps have gone close, and
        patched snapshots are saved."""
        self.loop = asyncio.get_running_loop()
        try:
            def found() -> list[dict]:
                conn = db.connect(self.db_path)
                try:
                    return left_open(conn)
                finally:
                    conn.close()
            if rows := await asyncio.to_thread(found):
                self.restore(rows)
                log.info("%d pane(s) left open by the last core wait for their nodes", len(rows))
        except Exception:  # noqa: BLE001
            log.exception("restoring panes left open failed")
        self.restored.set()
        while not changes.closing:
            try:
                await self.sweep_once()
            except Exception:  # noqa: BLE001 - one bad pass mustn't stop the sweep
                log.exception("pane sweep failed")
            await asyncio.sleep(SWEEP_SECONDS)


# ---------------------------------------------------------------- layouts


def check_layout(layout) -> None:
    """A layout: windows, each with tabs (and which is in front), each tab a tree of splits (`h` or `v`, a
    ratio, children) and panes (how to open each: a native kind, an extension's pane, or a terminal),
    never a pane's id. Raises Refused."""
    windows = layout.get("windows") if isinstance(layout, dict) else None
    if not isinstance(windows, list) or not 1 <= len(windows) <= MAX_WINDOWS:
        raise Refused(400, "invalid_request", f"layout: 1 to {MAX_WINDOWS} windows")
    count = [0]
    for w in windows:
        tabs = w.get("tabs") if isinstance(w, dict) else None
        if not isinstance(tabs, list) or not 1 <= len(tabs) <= MAX_TABS:
            raise Refused(400, "invalid_request", f"layout: each window has 1 to {MAX_TABS} tabs")
        front = w.get("tab", 0)
        if isinstance(front, bool) or not isinstance(front, int) or not 0 <= front < len(tabs):
            raise Refused(400, "invalid_request", "layout: a window's `tab` is the index of one of its tabs")
        for t in tabs:
            if not isinstance(t, dict) or "root" not in t or not isinstance(t.get("title", ""), str) \
                    or len(t.get("title") or "") > 100:
                raise Refused(400, "invalid_request", "layout: each tab has a root and at most a 100-character title")
            check_tree(t["root"], count)
    if len(compact(layout)) > MAX_LAYOUT:
        raise Refused(400, "invalid_request", f"layout: at most {MAX_LAYOUT // 1024} KiB")


def check_tree(root, count: list[int]) -> None:
    """A tab's tree. `count` carries the layout's panes so far."""

    def walk(node, depth: int) -> None:
        if depth > MAX_LAYOUT_DEPTH or not isinstance(node, dict):
            raise Refused(400, "invalid_request", f"layout: splits and panes, at most {MAX_LAYOUT_DEPTH} deep")
        if "split" in node:
            kids = node.get("children")
            if node["split"] not in ("h", "v") or not isinstance(kids, list) or not 1 <= len(kids) <= 8:
                raise Refused(400, "invalid_request", "layout: a split is h or v, with 1 to 8 children")
            ratio = node.get("ratio")
            if ratio is not None and (isinstance(ratio, bool) or not isinstance(ratio, (int, float)) or not 0 < ratio < 1):
                raise Refused(400, "invalid_request", "layout: a split's ratio is between 0 and 1")
            for k in kids:
                walk(k, depth + 1)
        elif "pane" in node:
            pane = node["pane"]
            if not isinstance(pane, dict) or "id" in pane:
                raise Refused(400, "invalid_request", "layout: a pane says how to open it, never its id")
            if not (pane.get("kind") in NATIVE
                    or (isinstance(pane.get("extension"), str) and NAME.fullmatch(pane["extension"])
                        and isinstance(pane.get("open"), str) and NAME.fullmatch(pane["open"]))):
                raise Refused(400, "invalid_request", "layout: a pane is one of core's (" + ", ".join(NATIVE)
                              + ") or an extension's (extension, open, target)")
            if pane.get("kind") == "extensions" and pane.get("listing") is not None and not (
                    isinstance(pane["listing"], str) and re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,99}/[a-z0-9][a-z0-9_-]{0,63}",
                                                                      pane["listing"])):
                raise Refused(400, "invalid_request", "layout: an extensions pane names a marketplace page as "
                                                      "publisher/id (pointman-ai/cam), or none for the list")
            if pane.get("kind") == "inbox" and pane.get("list") not in (None, *LISTS):
                raise Refused(400, "invalid_request", "layout: an inbox pane's list is one of " + ", ".join(LISTS)
                              + ", or none for the inbox")
            if pane.get("kind") == "project" and pane.get("project") is not None and not (
                    isinstance(pane["project"], str) and re.fullmatch(r"[A-Z][A-Z0-9]{1,9}", pane["project"])):
                raise Refused(400, "invalid_request", "layout: a project pane names its project's key (like MB), "
                                                      "or none while it's picking one")
            if "state" in pane:
                check_state(pane.get("kind"), pane["state"])
            if pane.get("instructions") is not None and not (isinstance(pane["instructions"], str)
                                                            and len(pane["instructions"]) <= MAX_INSTRUCTIONS):
                raise Refused(400, "invalid_request", "layout: a pane's instructions are text, at most "
                                                      f"{MAX_INSTRUCTIONS} characters")
            term = pane.get("terminal") if pane.get("kind") == "terminal" else None
            if isinstance(term, dict) and term.get("command") is not None \
                    and (term.get("kind") != "shell" or terminals.command_problem(term["command"])):
                raise Refused(400, "invalid_request", "layout: a terminal's command is a shell's, one line of at "
                                                      f"most {terminals.COMMAND_MAX} characters")
            if pane.get("kind") == "page" and not (isinstance(pane.get("url"), str)
                                                   and pane["url"].startswith("https://") and len(pane["url"]) <= 2048):
                raise Refused(400, "invalid_request", "layout: a page pane has its https:// url")
            count[0] += 1
            if count[0] > MAX_LAYOUT_PANES:
                raise Refused(400, "invalid_request", f"layout: at most {MAX_LAYOUT_PANES} panes")
        else:
            raise Refused(400, "invalid_request", "layout: each part is a split or a pane")

    walk(root, 0)


def check_state(kind, state) -> None:
    """A pane's `state` (docs/dev/panes.md, "Pane state"): where it's at, which the person's app and agents
    both write. The kinds core draws have their fields; any other pane's is an object for its extension.
    At most MAX_STATE as JSON."""
    def bad(why: str):
        raise Refused(400, "invalid_request", f"layout: a {kind or 'pane'} pane's state: {why}")

    if not isinstance(state, dict):
        bad("an object")
    if len(compact(state)) > MAX_STATE:
        bad(f"at most {MAX_STATE // 1024} KiB")
    fields = STATE_FIELDS.get(kind)
    if fields is None:
        return
    if unknown := sorted(set(state) - set(fields)):
        bad(f"{', '.join(unknown)} isn't one of its fields ({', '.join(fields)})")
    for k, v in state.items():
        if v is not None and not fields[k](v):
            bad(f"{k} isn't well formed")


def _short_list(v) -> bool:
    return isinstance(v, list) and len(v) <= 20 and all(isinstance(x, str) and 0 < len(x) <= 64 for x in v)


def _short(v) -> bool:
    return isinstance(v, str) and 0 < len(v) <= 64


def _filter(v) -> bool:
    return isinstance(v, dict) and set(v) <= {"status", "assignee", "sprint", "label"} and all(
        x is None or (_short_list(x) if k in ("status", "label") else _short(x)) for k, x in v.items())


# each kind core draws, its state's fields (None always clears one)
STATE_FIELDS = {
    "project": {"view": lambda v: v in ("board", "timeline"),
                "item": lambda v: isinstance(v, str) and bool(ITEM_KEY.fullmatch(v)),
                "filter": _filter},
    "thread": {"post": lambda v: type(v) is int and v > 0},
    "page": {"anchor": _short},
}


def device_of(conn, member_id: int, token_id: int | None) -> dict | None:
    """The device a token is (the app that registered its key, devices.py), or None for a token with no
    device: the CLI's, a node's."""
    if token_id is None:
        return None
    row = conn.execute("""SELECT id, name, share_panes FROM devices WHERE member_id = ? AND token_id = ?
                          ORDER BY id DESC LIMIT 1""", (member_id, token_id)).fetchone()
    return dict(row) if row is not None else None


def own(device: dict | None) -> int:
    """Which layout a device uses: its own (its id), or the shared one (0) when it shares or isn't a device."""
    return device["id"] if device is not None and not device["share_panes"] else 0


def layout_of(conn, member_id: int, workspace_id: int, device: dict | None = None, *, claim: bool = False):
    """The layout this device uses in the workspace (the shared one for no device), or None.

    The person's one layout from before panes went per device (`unclaimed`, pg.SCHEMA) is what each of
    their devices without one of its own still shows. With `claim`, the device reading it is the first, so
    it becomes that device's own (or, for a device that shares, the shared one it already is)."""
    key = own(device)
    rows = conn.execute("""SELECT * FROM layouts WHERE member_id = ? AND workspace_id = ?
                           AND (COALESCE(device_id, 0) = ? OR (device_id IS NULL AND unclaimed))""",
                        (member_id, workspace_id, key)).fetchall()
    row = next((r for r in rows if (r["device_id"] or 0) == key), None)
    before = next((r for r in rows if r["device_id"] is None and r["unclaimed"]), None)
    if device is None or before is None or (row is not None and row is not before):
        return row
    if not claim:
        return before
    return conn.execute("""UPDATE layouts SET device_id = ?, unclaimed = false
                           WHERE member_id = ? AND workspace_id = ? AND device_id IS NULL AND unclaimed
                           RETURNING *""", (key or None, member_id, workspace_id)).fetchone() \
        or layout_of(conn, member_id, workspace_id, device)


def save_layout(conn, *, member_id: int, workspace_id: int, version: int, layout: dict, by: int,
                device: dict | None = None) -> tuple[int, float]:
    """The layout this device uses (the shared one for no device), if `version` is the one it read (0 for
    none yet): (the new version, when). A `layout.updated` event goes to the apps that use it (pg.SCHEMA's
    trigger, v1/events.py)."""
    check_layout(layout)
    key = own(device)
    if device is not None:
        layout_of(conn, member_id, workspace_id, device, claim=True)     # the one from before, if it's the first
    t = db.now()
    with db.transaction(conn):
        cur = conn.execute("""SELECT version FROM layouts WHERE member_id = ? AND workspace_id = ?
                              AND COALESCE(device_id, 0) = ? FOR UPDATE""", (member_id, workspace_id, key)).fetchone()
        if (cur["version"] if cur else 0) != version:
            raise Refused(409, "conflict", f"the layout is at version {cur['version'] if cur else 0} now: read it again")
        if cur is None:
            conn.execute("""INSERT INTO layouts (member_id, workspace_id, device_id, version, layout, updated_at, updated_by)
                            VALUES (?, ?, ?, 1, ?, ?, ?)""", (member_id, workspace_id, key or None, compact(layout), t, by))
        else:
            conn.execute("""UPDATE layouts SET version = version + 1, layout = ?, updated_at = ?, updated_by = ?
                            WHERE member_id = ? AND workspace_id = ? AND COALESCE(device_id, 0) = ?""",
                         (compact(layout), t, by, member_id, workspace_id, key))
    return version + 1, t


def carry_over(conn, member_id: int, old_id: int, new_id: int) -> None:
    """One device's own layouts onto another of the person's, in each workspace, in place of any it has (its
    key replaced: devices.replace). Its apps get `layout.updated`, never at a version below the one they had.
    In a transaction (db.transaction)."""
    had = {r["workspace_id"]: r["version"] for r in conn.execute(
        "SELECT workspace_id, version FROM layouts WHERE member_id = ? AND device_id = ? FOR UPDATE", (member_id, new_id))}
    for r in conn.execute("SELECT workspace_id FROM layouts WHERE member_id = ? AND device_id = ? FOR UPDATE",
                          (member_id, old_id)).fetchall():
        ws = r["workspace_id"]
        if ws in had:
            conn.execute("DELETE FROM layouts WHERE member_id = ? AND workspace_id = ? AND device_id = ?",
                         (member_id, ws, new_id))
        conn.execute("""UPDATE layouts SET device_id = ?, version = GREATEST(version, ?)
                        WHERE member_id = ? AND workspace_id = ? AND device_id = ?""",
                     (new_id, had.get(ws, -1) + 1, member_id, ws, old_id))


def share(conn, member_id: int, device_id: int, on: bool) -> tuple[dict | None, bool]:
    """One of this person's devices starts or stops sharing its panes (James, thread 7235), in each workspace.
    Turned on, it moves onto the shared layout, or its own becomes that when there's none yet; turned off,
    it gets a copy of the shared one as its own. Either way its apps get `layout.updated`, never at a version
    below the one they had. (The device, or None when it isn't theirs; whether it changed.) In a transaction
    (db.transaction)."""
    d = conn.execute("SELECT id, name, share_panes FROM devices WHERE id = ? AND member_id = ? FOR UPDATE",
                     (device_id, member_id)).fetchone()
    if d is None or d["share_panes"] == on:
        return (dict(d) if d is not None else None), False
    spaces: dict[int, dict] = {}
    for r in conn.execute("""SELECT * FROM layouts WHERE member_id = ? AND (device_id = ? OR device_id IS NULL)
                             FOR UPDATE""", (member_id, device_id)):
        spaces.setdefault(r["workspace_id"], {})["mine" if r["device_id"] else "shared"] = r
    t = db.now()
    for ws, found in spaces.items():
        mine, shared = found.get("mine"), found.get("shared")
        if mine is not None and (not on or shared is not None):
            conn.execute("DELETE FROM layouts WHERE member_id = ? AND workspace_id = ? AND device_id = ?",
                         (member_id, ws, device_id))
        if on and shared is None:
            conn.execute("""UPDATE layouts SET device_id = NULL, unclaimed = false
                            WHERE member_id = ? AND workspace_id = ? AND device_id = ?""", (member_id, ws, device_id))
        elif on:
            conn.execute("""UPDATE layouts SET version = GREATEST(version, ?), unclaimed = false
                            WHERE member_id = ? AND workspace_id = ? AND device_id IS NULL""",
                         (mine["version"] + 1 if mine is not None else 0, member_id, ws))
        elif shared is not None:
            conn.execute("""INSERT INTO layouts (member_id, workspace_id, device_id, version, layout, updated_at,
                                                 updated_by) VALUES (?, ?, ?, ?, ?, ?, ?)""",
                         (member_id, ws, device_id, shared["version"], shared["layout"], t, shared["updated_by"]))
    return dict(conn.execute(f"UPDATE devices SET share_panes = {'true' if on else 'false'} WHERE id = ? "
                             "RETURNING id, name, share_panes", (device_id,)).fetchone()), True
