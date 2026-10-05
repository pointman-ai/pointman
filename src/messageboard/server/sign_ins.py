"""Signing an extension's account in from the apps (MB-216; James, thread 2850 [3021], shape in 2255
[3156], [3158]): the person taps Sign in on a form, signs in on any device, pastes the code the page
shows, and the value goes into the vault without anyone seeing it. Core's part:

- **A sign-in** (`sgn_N`) is two jobs for the machine's node: `credential.sign_in` (the extension starts
  and gives the link: its result is {url, prompt, item}) and, once the person pastes the code,
  `credential.code`. Its state comes from those: starting → code → storing → done, or failed.
- **The code** is kept in memory only, 5 minutes, and given once to the node of that machine.
- **The store:** that node may make one new version of exactly the item its start named, while the
  code job runs, within those 5 minutes. The version is the person's (they're on its access list, it's
  stored as them), and its log and the audit say it came through the node.
- A sign-in nobody finishes fails after 10 minutes.
"""

from __future__ import annotations

import re
import threading
import time

from . import audit, board, db, vault

CODE_SECONDS = 300
GIVE_UP = 600
LABEL = re.compile(r"[a-z0-9][a-z0-9._-]{0,31}")
FORM = re.compile(r"[a-z][a-z0-9_-]{0,63}")
EXT = re.compile(r"[a-z][a-z0-9_]{1,31}")

_codes: dict[int, tuple[str, float]] = {}       # sign-in -> (code, until): memory only, never the database
_lock = threading.Lock()


class SignInError(Exception):
    def __init__(self, status: int, message: str):
        super().__init__(message)
        self.status = status


def _queue(conn, kind: str, params: dict, machine: str, member_id: int, handle: str, ws: int) -> int:
    t = db.now()
    return conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine, workspace_id,
                                                 created_at, updated_at)
                           VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                        (kind, db.dumps(params), handle, member_id, machine, ws, t, t)).fetchone()[0]


def start(conn, ws: int, member_id: int, ext: str, form: str, label: str, machine: str) -> int:
    """A sign-in, and its first job for the machine's node (inside the caller's transaction)."""
    if not EXT.fullmatch(ext or ""):
        raise SignInError(400, "an extension's id, like rota")
    if not FORM.fullmatch(form or ""):
        raise SignInError(400, "form: the form's id, from the node's credentials")
    label = (label or "").strip().lower()
    if label and not LABEL.fullmatch(label):
        raise SignInError(400, "label: lowercase letters, digits, . _ -")
    if not machine:
        raise SignInError(400, "machine: where the extension runs")
    who = board.member(conn, member_id)
    sid = conn.execute("""INSERT INTO sign_ins (workspace_id, member_id, machine, ext, form, label, created_at)
                          VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                       (ws, member_id, machine, ext, form, label, db.now())).fetchone()[0]
    rid = _queue(conn, "credential.sign_in", {"ext": ext, "form": form, "label": label, "person": who["handle"],
                                              "sign_in": f"sgn_{sid}"}, machine, member_id, who["handle"], ws)
    conn.execute("UPDATE sign_ins SET start_request = ? WHERE id = ?", (rid, sid))
    return sid


def row(conn, sid: int):
    return conn.execute("SELECT * FROM sign_ins WHERE id = ?", (sid,)).fetchone()


def _req(conn, rid: int | None):
    return conn.execute("SELECT status, message, result FROM requests WHERE id = ?", (rid,)).fetchone() if rid else None


def state(conn, s) -> dict:
    """{state, url, prompt, item, version, error} from its jobs."""
    out = {"state": "starting", "url": None, "prompt": None, "item": None, "version": None, "error": None}
    first, second = _req(conn, s["start_request"]), _req(conn, s["code_request"])
    if first is not None and first["status"] == "done":
        got = db.loads(first["result"], {}) or {}
        out.update(url=got.get("url"), prompt=got.get("prompt"), item=got.get("item"), state="code")
    for r in (first, second):
        if r is not None and r["status"] in ("failed", "cancelled"):
            return {**out, "state": "failed", "error": (r["message"] or r["status"])[:300]}
    if second is not None:
        if second["status"] == "done":
            got = db.loads(second["result"], {}) or {}
            return {**out, "state": "done", "item": got.get("item") or out["item"], "version": got.get("version")}
        out["state"] = "storing"
    if out["state"] != "done" and db.now() - s["created_at"] > GIVE_UP:
        return {**out, "state": "failed", "error": "it took more than 10 minutes: start again"}
    return out


def give_code(conn, s, code: str) -> None:
    """The code the person pasted: kept in memory for its node, which is asked to finish."""
    code = (code or "").strip()
    if not code or len(code) > 4096:
        raise SignInError(400, "code: what the sign-in page showed")
    now = state(conn, s)
    if now["state"] != "code":
        raise SignInError(409, f"this sign-in isn't waiting for a code (it's {now['state']})")
    with _lock:
        _codes[s["id"]] = (code, time.time() + CODE_SECONDS)
    who = board.member(conn, s["member_id"])
    rid = _queue(conn, "credential.code", {"ext": s["ext"], "form": s["form"], "label": s["label"],
                                           "sign_in": f"sgn_{s['id']}"},
                 s["machine"], s["member_id"], who["handle"], s["workspace_id"])
    conn.execute("UPDATE sign_ins SET code_request = ?, code_at = ? WHERE id = ?", (rid, db.now(), s["id"]))


def take_code(s) -> str | None:
    """The code, once, to the sign-in's own node, while it's fresh."""
    with _lock:
        got = _codes.pop(s["id"], None)
    if got is None or got[1] < time.time():
        return None
    return got[0]


def store(conn, s, name: str, machine: str) -> int:
    """The node's one new version of the sign-in's item (inside the caller's transaction): the person's,
    sealed to every approved machine. Returns its secret id."""
    now = state(conn, s)
    second = _req(conn, s["code_request"])
    if s["machine"] != machine:
        raise SignInError(403, f"that sign-in is {s['machine']}'s")
    if now["state"] != "storing" or second is None or second["status"] not in ("queued", "running"):
        raise SignInError(409, "that sign-in isn't storing now")
    if s["secret_id"] is not None:
        raise SignInError(409, "that sign-in stored its value already")
    if s["code_at"] is None or db.now() - s["code_at"] > CODE_SECONDS:
        raise SignInError(409, "the code was given more than 5 minutes ago: start again")
    if not now["item"] or name != now["item"]:
        raise SignInError(403, f"that sign-in stores {now['item'] or 'nothing yet'}, not {name}")
    sid = vault.store(conn, name=name, member_id=s["member_id"], machine=vault.APP, grant=[], hours=None,
                      note="", channel_id=None, thread_id=None, title=None, text="")
    conn.execute("UPDATE vault_items SET workspace_id = ? WHERE name = ?", (s["workspace_id"], name))
    conn.execute("UPDATE sign_ins SET secret_id = ? WHERE id = ?", (sid, s["id"]))
    audit.record(conn, s["member_id"], "secret.store", name,
                 {"via": f"node {machine}", "sign_in": f"sgn_{s['id']}", "version": vault.get(conn, sid)["version"]},
                 workspace_id=s["workspace_id"])
    return sid


def made_by(conn, secret_id: int):
    """The sign-in a version came from, if one did."""
    return conn.execute("SELECT * FROM sign_ins WHERE secret_id = ?", (secret_id,)).fetchone()
