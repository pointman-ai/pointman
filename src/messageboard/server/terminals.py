"""Terminals from the apps (docs/dev/terminals.md; MB-259, core's part MB-264): agents' questions as
cards, their sessions watched, and a shell on any node.

**Questions.** A node whose resident agent's session is `blocked` reads the question there and sends
it (POST /v1/node/questions). Core posts it as a card, by the agent, in the thread of its running run (else
its latest: one agent is one session, in no thread of its own): the post's `question`. A workspace owner answers with a tap, and core sends the node `session.answer`, which types
the key into the pane. When the pane is no longer blocked the node says the question is gone. Each
change of state is a `question.updated` event (pg.SCHEMA's trigger on questions).

**Terminals.** An owner's app asks for one (POST …/terminals) with a fresh key sealed to the machine's
vault key; core sends that machine's node `terminal.open`, then relays `term` and `term_ctl` frames by
id between the opener's apps and that node, here in memory (the Relay). Core never has the key: frames
are ChaCha20-Poly1305 under it, and core neither opens, keeps nor logs them, and drops a frame for an id
its sender doesn't hold (and tells an app so: `closed`, reason `gone`). A terminal closes when either side
says so, or when its node's stream drops and it isn't claimed back. An agent's session also closes after 15
idle minutes, 30 s after the opener's last app left the stream, or after 8 hours; a shell stays until it's
closed, for its app to come back to (`reattach`). Opening, closing and answers are audited with who, where,
how long and how many bytes: never what.
"""

from __future__ import annotations

import asyncio
import base64
import binascii
import json
import logging
import re
import threading
import time
from dataclasses import dataclass

from ..typed import jobparams
from . import audit, board, db, names

log = logging.getLogger("messageboard.terminals")

OPEN_KIND = "terminal.open"
ANSWER_KIND = "session.answer"
DRIVE_KIND = "terminal.drive"             # an agent typing in, or reading, a shell it was let drive
# a question's and a terminal's row with its machine's name and its agents' handles under their keys from before:
# the rows keep their numbers (TYPES-19)
QUESTION = """SELECT q.*, mc.name AS machine, m.handle FROM questions q JOIN machines mc ON mc.id = q.machine_id
              JOIN members m ON m.id = q.member_id"""
TERMINAL = """SELECT t.*, mc.name AS machine, a.handle, d.handle AS driver FROM terminals t
              JOIN machines mc ON mc.id = t.machine_id LEFT JOIN members a ON a.id = t.agent_id
              LEFT JOIN members d ON d.id = t.driver_id"""
DRIVE_OPS = ("send", "read", "wait")
DRIVER_SECONDS = 3600                     # a driver's time from the open, renewed by the node on each use
# core's own commands to a node, sent only by its own routes (owners' devices only: here, permissions.py,
# panes.py's) and only to a node bound to that machine, never claimed over HTTP: a terminal's, an answer's, a
# permission rule's, a pane's and a secret shown in an app (v1/secrets.py's secret.reveal, which carries a seal
# and a signature) and a workflow's run step (workflow_runs.RUN_KIND, FLOW-37: a script, run as its robot, which only
# its workflow queues). `device.` stays core's too, so no one queues a node a job by that name
CORE_KINDS = ("terminal.", "session.", "permission.", "pane.", "device.", "secret.", "workflow.")
CORE_KINDS_SQL = ("(substr(kind, 1, 9) = 'terminal.' OR substr(kind, 1, 8) = 'session.'"
                  " OR substr(kind, 1, 11) = 'permission.' OR substr(kind, 1, 5) = 'pane.'"
                  " OR substr(kind, 1, 7) = 'device.' OR substr(kind, 1, 7) = 'secret.'"
                  " OR substr(kind, 1, 9) = 'workflow.')")
KINDS = ("permission", "question")
TERMINAL_KINDS = ("session", "shell")
SEALED_KEY_BYTES = 32 + 12 + 32 + 16      # the vault's v1 seal of a 32-byte key: ephemeral key, nonce, key, tag
IDLE_SECONDS = 15 * 60                    # a session with no frame either way for this long: closed (the node counts
                                          # the same); never a shell, which waits for its app (reattach)
APP_GRACE_SECONDS = 30                    # a session's opening app gone this long: closed (a phone's blip isn't)
UNTAKEN_SECONDS = 60                      # no node took terminal.open by then: closed
MAX_SECONDS = 8 * 3600                    # whatever happens, a session closes after this long (the node's limit too)
SHELL_MAX_SECONDS: float | None = None    # and a shell: until it's closed (James's pick, thread 6653 [7831])
RESUME_SECONDS = 60                       # a terminal whose node left (or core restarted) waits this long to be claimed
CLAIM_SECONDS = 5                         # a node back on the stream claims its machine's terminals by then
MAX_CLAIMS = 64
CLOSE_WAIT_SECONDS = 10                   # a route closing one waits this long for its close to be told and recorded
SWEEP_SECONDS = 10
OPEN_PER_PERSON = 8
MAX_OPTIONS = 12
# a resize's (and opened's) size: what the node takes (terminals.rs), so a bigger one is dropped here rather than
# passed on to be dropped there (stream.proto's TermCtlFrame.Resize, TYPES-6)
MAX_COLS, MAX_ROWS = 1000, 500
APP_OPS = ("resize", "keys", "close", "reattach")     # what an app may send about a terminal (reattach: its
                                                     # opening app back, for the screen under a new epoch)
NODE_OPS = ("opened", "closed", "close", "direct", "driver", "resumed")  # and a node (direct: a path attached or
                                     # gone, or where it is; driver: who may type there now, and until; resumed: a
                                     # reattach's new epoch)
NUMBER = re.compile(r"[0-9]{1,18}")       # ids' numbers: ASCII digits only ("²" is a digit to str.isdigit)
OPTION_KEY = re.compile(r"[\x20-\x7e]{1,16}")    # typed into a pane: printable ASCII, never a control key
PANE = re.compile(r"[A-Za-z0-9:._-]{1,128}")
CONTROL = re.compile(r"[\x00-\x08\x0b-\x1f\x7f-\x9f]")    # shown, never obeyed: no escapes in a card
COMMAND_MAX = 1024                        # a shell's command (EXT-16): one line, as the device signs it
COMMAND_CONTROL = re.compile(r"[\x00-\x1f\x7f-\x9f]")    # nor a tab or a newline
# Claude Code's countdown to denying a permission on its own ("will automatically deny this request in 1:58") ticks
# every second: the same question each time, never a new card (James, thread 1018 [9711]: 39 cards for one ask)
COUNTDOWN = re.compile(r"(automatically deny this request) in \d+:\d{2}")
ADDRESS = re.compile(r"[0-9A-Fa-f.:%a-z]{2,64}")   # an IPv4 or IPv6 address (with a zone), for a direct path
HANDLE = re.compile(r"[a-z0-9][a-z0-9_-]{0,63}")
IROH_ID = re.compile(r"[a-z0-9]{1,64}")
MAX_ADDRS = 8


class Refused(Exception):
    """Why a question or terminal can't be: an HTTP status, a /v1 error code and words."""

    def __init__(self, status: int, code: str, message: str):
        super().__init__(message)
        self.status, self.code, self.message = status, code, message


# ---------------------------------------------------------------- questions


def thread_number(value) -> int | None:
    """A thread as a node or an app names it: its number, or "thr_868"."""
    if isinstance(value, bool):
        return None
    if isinstance(value, int):
        return value
    if isinstance(value, str):
        n = value.removeprefix("thr_")
        return int(n) if NUMBER.fullmatch(n) else None
    return None


def root_in(conn, workspace_id: int, thread: int):
    """The thread's first post, if it's in this workspace."""
    row = conn.execute("""SELECT m.* FROM messages m JOIN channels c ON c.id = m.channel_id
                          WHERE m.id = ? AND c.workspace_id = ? AND m.deleted = 0""", (thread, workspace_id)).fetchone()
    if row is not None and row["thread_id"]:
        return root_in(conn, workspace_id, row["thread_id"])
    return row


def agent_in(conn, workspace_id: int, handle: str):
    """An agent of this workspace, by handle, not despawned."""
    return conn.execute(f"""SELECT m.*, {names.member_machines('m')} FROM members m JOIN workspace_members w ON w.member_id = m.id
                           WHERE m.handle = ? AND w.workspace_id = ? AND m.kind = 'agent'
                             AND m.despawned_at IS NULL""",
                        ((handle or "").lstrip("@").lower(), workspace_id)).fetchone()


def run_thread(conn, workspace_id: int, agent):
    """The thread the agent is working in: its running run's, else its latest run's. None if it has had none."""
    row = conn.execute("""SELECT thread_id FROM agent_runs WHERE member_id = ? AND thread_id IS NOT NULL
                          ORDER BY (status = 'running') DESC, id DESC LIMIT 1""", (agent["id"],)).fetchone()
    return root_in(conn, workspace_id, row["thread_id"]) if row else None


def on_machine(conn, agent, machine: str) -> bool:
    """The agent runs on this machine: the registry says so, or its node reports a resident session there."""
    row = conn.execute(f"SELECT {names.machine_named('machine_id')} FROM agent_settings WHERE member_id = ?",
                       (agent["id"],)).fetchone()
    if row is not None and row["machine"] == machine:
        return True
    return conn.execute("""SELECT 1 FROM resident_sessions WHERE machine_id = (SELECT id FROM machines WHERE name = ?)
                           AND member_id = ? LIMIT 1""", (machine, agent["id"])).fetchone() is not None


def clean_text(text: str) -> str:
    """A pane's words as a card shows them: no control characters but new lines and tabs."""
    return CONTROL.sub("", text)


def clean_options(options) -> list[dict]:
    out, keys = [], set()
    for o in options or []:
        key, label = str(o.get("key") or ""), " ".join(clean_text(str(o.get("label") or "")).split())[:200]
        if not OPTION_KEY.fullmatch(key):
            raise Refused(400, "invalid_request", "options: a key is 1 to 16 printable ASCII characters")
        if not label or key in keys:
            raise Refused(400, "invalid_request", "options: each needs a key and a label, and keys differ")
        keys.add(key)
        out.append({"key": key, "label": label})
    if not out or len(out) > MAX_OPTIONS:
        raise Refused(400, "invalid_request", f"options: 1 to {MAX_OPTIONS}")
    return out


def steady(text: str) -> str:
    """A pane's question without what changes while it waits (Claude Code's auto-deny countdown)."""
    return COUNTDOWN.sub(r"\1 soon", text)


def card_text(kind: str, text: str, options: list[dict]) -> str:
    """The card as words, for an app that doesn't draw cards and an agent reading the thread. The pane's
    text is all in a code block, so nothing in it can @mention anyone."""
    head = "🔐 **Waiting for permission**" if kind == "permission" else "❓ **Waiting for an answer**"
    inner = text.rstrip() + "\n\n" + "\n".join(f"  {o['key']}. {o['label']}" for o in options)
    longest = run = 0
    for ch in inner:                      # the longest run of backticks in it, so the fence is longer
        run = run + 1 if ch == "`" else 0
        longest = max(longest, run)
    fence = "`" * max(3, longest + 1)
    return f"{head} · answer in the app\n{fence}\n{inner}\n{fence}"


def ask(conn, *, workspace_id: int, machine: str, agent, root, pane: str, kind: str, text: str,
        options: list[dict]) -> tuple[int, bool]:
    """The question a pane is blocked on, as a card in the agent's thread. The same question again from
    the same pane (a node that reconnected) is the one already open; a different one replaces it.
    Returns (its id, whether it's new)."""
    text = steady(text)
    open_ = conn.execute(QUESTION + """ WHERE q.machine_id = (SELECT id FROM machines WHERE name = ?) AND q.pane = ?
                                       AND q.state = 'open'""", (machine, pane)).fetchall()
    for q in open_:
        if q["text"] == text and db.loads(q["options"], []) == options and q["handle"] == agent["handle"] \
                and q["thread"] == root["id"]:
            return q["id"], False
    t = db.now()
    with db.transaction(conn):
        for q in open_:
            conn.execute("UPDATE questions SET state = 'gone', updated_at = ? WHERE id = ?", (t, q["id"]))
        mid = board.post(conn, root["channel_id"], agent["id"], card_text(kind, text, options), thread_id=root["id"],
                         kind="question", machine=machine)
        qid = conn.execute("""INSERT INTO questions (workspace_id, channel_id, message_id, machine_id, member_id, thread,
                                                     pane, kind, text, options, created_at, updated_at)
                              VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                           (workspace_id, root["channel_id"], mid, names.machine_number(conn, machine, make=True),
                            agent["id"], root["id"], pane, kind, text, json.dumps(options), t, t)).fetchone()[0]
        from ..typed import blockrows   # (it imports this module's importers) the card, in place of its words
        blockrows.carded(conn, mid, "question")
    return qid, True


def gone(conn, q) -> None:
    """The pane isn't blocked any more. An answered question stays answered (typing the answer is what
    unblocked it)."""
    if q["state"] == "open":
        conn.execute("UPDATE questions SET state = 'gone', updated_at = ? WHERE id = ? AND state = 'open'",
                     (db.now(), q["id"]))


def answer(conn, q, key: str, p, workspace_id: int, signed: dict | None = None, device: str | None = None) -> int:
    """An owner's answer: the question is answered and its node is sent `session.answer`, which types the
    key into the pane. Returns the command's request id."""
    if key not in {o["key"] for o in db.loads(q["options"], [])}:
        raise Refused(400, "invalid_request", "key: one of the question's options")
    if conn.execute("SELECT 1 FROM messages WHERE id = ? AND deleted = 0", (q["message_id"],)).fetchone() is None:
        raise Refused(409, "conflict", "that question's card was deleted")
    t = db.now()
    with db.transaction(conn):
        if not conn.execute("""UPDATE questions SET state = 'answered', answer = ?, answered_by = ?, answered_at = ?,
                               updated_at = ? WHERE id = ? AND state = 'open'""",
                            (key, p.member_id, t, t, q["id"])).rowcount:
            raise Refused(409, "conflict", "that question isn't open any more")
        rid = queue(conn, ANSWER_KIND, {"question": f"q_{q['id']}", "handle": q["handle"], "key": key,
                                        "signed": signed}, q["machine"], p, workspace_id)
        conn.execute("UPDATE questions SET request_id = ? WHERE id = ?", (rid, q["id"]))
        audit.by(conn, p, "question.answered", f"q_{q['id']}",
                 {"machine": q["machine"], "kind": q["kind"], "target": f"@{q['handle']}",
                  "key": key, "device": device}, workspace_id)
    return rid


def answer_failed(conn, request) -> None:
    """Its node couldn't type the answer (the pane had moved on, say): the question is open again, unless
    the pane has gone since."""
    conn.execute("""UPDATE questions SET state = 'open', answer = NULL, answered_by = NULL, answered_at = NULL,
                    updated_at = ? WHERE request_id = ? AND state = 'answered'""", (db.now(), request["id"]))


def queue(conn, kind: str, params: dict, machine: str, p, workspace_id: int) -> int:
    t = db.now()
    return conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine_id, workspace_id,
                                                 created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                        (kind, json.dumps(jobparams.params(kind, params)), p.handle, p.member_id,
                         names.known_machine(conn, machine), workspace_id, t, t)).fetchone()[0]


def owners(conn, workspace_id: int) -> list[int]:
    """The workspace's owners, the first first."""
    return [r[0] for r in conn.execute("""SELECT member_id FROM workspace_members WHERE workspace_id = ? AND role = 'owner'
                                          ORDER BY joined_at, member_id""", (workspace_id,))]


# ---------------------------------------------------------------- terminals


def sealed_key_ok(value: str) -> bool:
    """A fresh 32-byte key sealed in the vault's v1 format (as `/secrets add` seals): core can check its
    size, never open it."""
    try:
        return len(base64.b64decode(value, validate=True)) == SEALED_KEY_BYTES
    except (binascii.Error, ValueError):
        return False


def command_problem(command) -> str | None:
    """Why a shell's `command` (a line it runs instead of a prompt, like `nvim .`) can't be one, else None."""
    if not isinstance(command, str) or not command.strip():
        return "a line to run, like nvim ."
    if len(command) > COMMAND_MAX:
        return f"at most {COMMAND_MAX} characters"
    if COMMAND_CONTROL.search(command):
        return "one line, with no control characters"
    return None


def target_of(kind: str, handle: str | None, folder: str | None, command: str | None = None) -> str:
    """What a terminal is of, for the audit: an agent's session, or a shell in a folder (and what it runs)."""
    if kind == "session":
        return f"@{handle}"
    return f"{folder or '~'}: {command}" if command else folder or "~"


def open_terminal(conn, *, p, workspace_id: int, machine: str, kind: str, handle: str | None, folder: str | None,
                  cols: int, rows: int, sealed_key: str, open_id: str | None = None, signed: dict | None = None,
                  device: str | None = None, driver: str | None = None, driver_until: int | None = None,
                  driver_mode: str | None = None, pane_ref: str | None = None,
                  command: str | None = None) -> tuple[int, int, float]:
    """The record and the node's command: (terminal id, request id, opened at). At most OPEN_PER_PERSON
    open at once, counted under the transaction's writer lock, so two opens at once can't both pass. A
    `driver` is the agent the person lets read (`driver_mode` read) or type (type) here until `driver_until`
    (docs/dev/agent-terminals.md). A shell's `command` is the line it runs, as the device signed it."""
    t = db.now()
    with db.transaction(conn):
        if conn.execute("SELECT COUNT(*) FROM terminals WHERE member_id = ? AND closed_at IS NULL",
                        (p.member_id,)).fetchone()[0] >= OPEN_PER_PERSON:
            raise Refused(429, "rate_limited", f"at most {OPEN_PER_PERSON} terminals open at once: close one")
        if pane_ref and conn.execute("""SELECT 1 FROM terminals WHERE member_id = ? AND pane_ref = ?
                                        AND closed_at IS NULL AND token_id IS DISTINCT FROM ?""",
                                     (p.member_id, pane_ref, getattr(p, "token_id", None))).fetchone():
            # a pane on a layout two devices share: the first to open it holds it (its key is that app's). The
            # same app opening it again had its view freeze: the route closed the old one first (ttyapp, 6653 [7836])
            raise Refused(409, "conflict", "that pane's shell is open already, on another of your devices")
        tid, = conn.execute("""INSERT INTO terminals (workspace_id, member_id, token_id, machine_id, kind, agent_id,
                                                      folder, opened_at, driver_id, driver_until, driver_mode,
                                                      pane_ref, command)
                               VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                            (workspace_id, p.member_id, getattr(p, "token_id", None),
                             names.known_machine(conn, machine), kind, names.member_number(conn, handle), folder, t,
                             names.member_number(conn, driver), driver_until, driver_mode, pane_ref,
                             command)).fetchone()
        rid = queue(conn, OPEN_KIND, {"terminal": f"term_{tid}", "kind": kind, "handle": handle,
                                      "folder": folder, "cols": cols, "rows": rows, "sealed_key": sealed_key,
                                      "keys": kind == "shell", "open_id": open_id, "signed": signed}
                    | ({"driver": driver, "driver_until": driver_until, "driver_mode": driver_mode} if driver else {})
                    | ({"command": command} if command else {}),
                    machine, p, workspace_id)
        conn.execute("UPDATE terminals SET request_id = ? WHERE id = ?", (rid, tid))
        audit.by(conn, p, "terminal.opened", f"term_{tid}",
                 {"machine": machine, "kind": kind, "target": target_of(kind, handle, folder, command),
                  "device": device}
                 | ({"driver": f"@{driver}", "driver_mode": driver_mode} if driver else {}), workspace_id)
    return tid, rid, t


# ---------------------------------------------------------------- agents driving a shell (agent-terminals.md)


def driven(conn, workspace_id: int, person: int, pane_ref: str | None):
    """The open shell of the person's that an agent opened as the layout pane `pane_ref`, else None."""
    if not pane_ref:
        return None
    return conn.execute(TERMINAL + """ WHERE t.workspace_id = ? AND t.member_id = ? AND t.pane_ref = ?
                                      AND t.closed_at IS NULL ORDER BY t.id DESC LIMIT 1""",
                        (workspace_id, person, pane_ref)).fetchone()


def drive(conn, term, agent, op: str, params: dict) -> int:
    """Queue `terminal.drive` for the node that holds the terminal: the request id. Refused unless the agent
    is its driver, and its time hasn't run out (the node checks both again, against what the app signed)."""
    if term["driver"] != agent.handle:
        who = f"@{term['driver']}" if term["driver"] else "no agent"
        raise Refused(403, "forbidden", f"{who} may use that terminal: ask them to tap Let @{agent.handle} read "
                                        f"(or type) on it")
    if op == "send" and term["driver_mode"] != "type":
        raise Refused(403, "forbidden", f"you may only read that terminal: ask them to tap Let @{agent.handle} type")
    if term["driver_until"] is not None and term["driver_until"] < db.now():
        raise Refused(403, "forbidden", "your time typing there ran out: ask them to let you again")
    with db.transaction(conn):
        rid = conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine_id, workspace_id,
                                                    created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                           (DRIVE_KIND, json.dumps(jobparams.params(DRIVE_KIND, {"terminal": f"term_{term['id']}",
                                                                             "handle": agent.handle, "op": op, **params})),
                            agent.handle, agent.member_id, names.known_machine(conn,
                                                                                term["machine"]), term["workspace_id"], db.now(),
                            db.now())).fetchone()[0]
        audit.record(conn, agent.member_id, "terminal.driven", f"term_{term['id']}",
                     {"machine": term["machine"], "op": op,
                      "bytes": len((params.get("text") or "").encode()) + sum(len(k) for k in params.get("keys") or [])},
                     token_id=getattr(agent, "token_id", None), token_kind=getattr(agent, "token_kind", None),
                     workspace_id=term["workspace_id"])
    return rid


class DriveWaits:
    """In-process: the agents' tools waiting on a drive's answer, woken the moment its node reports
    (PATCH /api/requests/{id}, from a route's worker thread), not after the change feed's burst window."""

    def __init__(self):
        self._lock = threading.Lock()
        self._waits: dict[int, tuple[asyncio.AbstractEventLoop, asyncio.Event]] = {}

    def add(self, rid: int) -> asyncio.Event:
        ev = asyncio.Event()
        with self._lock:
            self._waits[rid] = (asyncio.get_running_loop(), ev)
        return ev

    def drop(self, rid: int) -> None:
        with self._lock:
            self._waits.pop(rid, None)

    def answered(self, rid: int) -> None:
        with self._lock:
            got = self._waits.get(rid)
        if got is not None:
            got[0].call_soon_threadsafe(got[1].set)


drive_waits = DriveWaits()


def forget_drive(conn, rid: int) -> None:
    """A drive answered (or given up on): its job keeps which terminal, who and what op, never the text typed,
    the pattern or the screen it answered with."""
    row = conn.execute("SELECT params FROM requests WHERE id = ?", (rid,)).fetchone()
    kept = {k: v for k, v in (db.loads(row["params"], {}) if row else {}).items() if k in ("terminal", "handle", "op")}
    conn.execute("UPDATE requests SET params = ?, result = NULL WHERE id = ?", (json.dumps(kept), rid))


def record_close(conn, tid: int, reason: str, up: int, down: int) -> None:
    """A terminal closed: its record, its job finished (without its sealed key), and the audit's entry."""
    row = conn.execute(TERMINAL + " WHERE t.id = ?", (tid,)).fetchone()
    if row is None or row["closed_at"] is not None:
        return
    t = db.now()
    with db.transaction(conn):
        conn.execute("UPDATE terminals SET closed_at = ?, close_reason = ?, bytes_up = ?, bytes_down = ? WHERE id = ?",
                     (t, reason, up, down, tid))
        if row["request_id"]:
            req = conn.execute("SELECT params FROM requests WHERE id = ?", (row["request_id"],)).fetchone()
            kept = {k: v for k, v in (db.loads(req["params"], {}) if req else {}).items() if k != "sealed_key"}
            conn.execute("""UPDATE requests SET params = ?, status = CASE WHEN status IN ('queued', 'running') THEN 'done'
                            ELSE status END, message = COALESCE(message, ?), updated_at = ? WHERE id = ?""",
                         (json.dumps(kept), f"closed: {reason}", t, row["request_id"]))
        audit.record(conn, row["member_id"], "terminal.closed", f"term_{tid}",
                     {"machine": row["machine"], "kind": row["kind"],
                      "target": target_of(row["kind"], row["handle"], row["folder"], row["command"]),
                      "seconds": round(t - row["opened_at"]), "bytes_up": up, "bytes_down": down, "reason": reason},
                     token_id=row["token_id"], token_kind="app", workspace_id=row["workspace_id"])


def left_open(conn) -> list[dict]:
    """At start: the terminals a core before this one had open, for their nodes to claim (Relay.restore): who
    opened each, where, and whether it was signed (its keys then never go in plaintext)."""
    rows = conn.execute("""SELECT t.id, t.member_id, t.token_id, mc.name AS machine, t.kind, t.request_id, t.opened_at,
                                  r.params
                           FROM terminals t JOIN machines mc ON mc.id = t.machine_id
                           LEFT JOIN requests r ON r.id = t.request_id
                           WHERE t.closed_at IS NULL ORDER BY t.id""").fetchall()
    return [{**dict(r), "signed": bool((db.loads(r["params"], {}) or {}).get("signed"))} for r in rows]


@dataclass
class Live:
    """A terminal open now, as the relay holds it."""
    id: int
    member_id: int
    token_id: int | None              # the app that opened it: the only one with its key
    machine: str
    request_id: int
    opened: float                     # monotonic, as are the others
    seen: float                       # the last frame, either way
    node: str | None = None           # the node stream (its connection id) that was sent terminal.open
    up: int = 0                       # bytes app → node
    down: int = 0                     # bytes node → app
    apps_left: float | None = None    # when the opening app left the stream
    signed: bool = False              # opened with a device's signature: its keys go sealed, never in plaintext
    direct: bool = False              # its frames go on a path of their own (docs/dev/terminals.md): never idle here
    away: float | None = None         # its node left (or core restarted) then: it waits RESUME_SECONDS to be claimed
    away_reason: str = "node gone"    # what it closes as if nobody claims it
    epoch: int = 0                    # the last resume's: its key is the epoch's (docs/dev/terminals.md, Resume)
    kind: str = "session"             # a shell stays while no app looks; a session closes as before
    reattach: bool = False            # its app reattached while its node was away: passed on once it's claimed


def _bytes(data: str) -> int:
    """How many bytes a frame's base64 carries, without decoding it."""
    return len(data) * 3 // 4 - (2 if data.endswith("==") else 1 if data.endswith("=") else 0)


def _id(value) -> int | None:
    if isinstance(value, str) and value.startswith("term_") and NUMBER.fullmatch(value[5:]):
        return int(value[5:])
    return None


def frame(msg: dict, ops: tuple[str, ...]) -> tuple[int, dict] | None:
    """A `term` or `term_ctl` frame as core passes it on: only its own fields, checked; None for one that
    isn't well formed, or an op this side doesn't send."""
    tid = _id(msg.get("id"))
    if tid is None:
        return None
    if msg.get("t") == "term":
        seq, data = msg.get("seq"), msg.get("data")
        if type(seq) is not int or not 0 <= seq < 1 << 64 or not isinstance(data, str):
            return None
        return tid, {"t": "term", "id": msg["id"], "seq": seq, "data": data}
    op = msg.get("op")
    if op not in ops:
        return None
    out = {"t": "term_ctl", "id": msg["id"], "op": op}
    for k, top in (("cols", MAX_COLS), ("rows", MAX_ROWS)):
        v = msg.get(k)
        if type(v) is int and 1 <= v <= top:
            out[k] = v
    if op == "resize" and not ("cols" in out and "rows" in out):
        return None
    if op == "keys":
        if not isinstance(msg.get("on"), bool):
            return None
        out["on"] = msg["on"]
    if op in ("close", "closed"):
        out["reason"] = str(msg.get("reason") or "")[:200]
    if op == "closed":                    # a direct terminal's bytes, which core didn't see: recorded, not passed on
        for k in ("bytes_up", "bytes_down"):
            v = msg.get(k)
            if type(v) is int and 0 <= v < 1 << 62:
                out[k] = v
    if op == "opened" and (direct := _direct(msg.get("direct"))) is not None:
        out["direct"] = direct
    if op == "direct":                    # a path attached or gone (on), where it can be reached now (direct), or both
        if isinstance(msg.get("on"), bool):
            out["on"] = msg["on"]
        if (direct := _direct(msg.get("direct"))) is not None:
            out["direct"] = direct
        if "on" not in out and "direct" not in out:
            return None
    if op == "resumed":                   # a reattach's new epoch (docs/dev/terminals.md, Coming back to a shell)
        epoch = msg.get("epoch")
        if type(epoch) is not int or not 1 <= epoch < 1 << 32:
            return None
        out["epoch"] = epoch
        if isinstance(msg.get("screen"), bool):   # its redraw (the shell's screen) comes next
            out["screen"] = msg["screen"]
    if op == "driver":                    # the node's word on who may type now: a handle and until, or none
        handle, until = msg.get("handle"), msg.get("until")
        mode = msg.get("mode")
        if handle is None:
            out["handle"], out["until"], out["mode"] = None, None, None
        elif (isinstance(handle, str) and HANDLE.fullmatch(handle) and type(until) is int and 0 < until < 1 << 40
              and mode in ("read", "type")):
            out["handle"], out["until"], out["mode"] = handle, until, mode
        else:
            return None
    return tid, out


def _direct(value) -> dict | None:
    """Where a node says its terminal can be reached directly (docs/dev/terminals.md, Direct paths): checked,
    and only those fields. None for none, or one that isn't well formed."""
    if not isinstance(value, dict):
        return None
    port, addrs = value.get("port"), value.get("addrs", [])
    # the listener (port, addrs) and iroh are each on or off on their own: either may be missing, not both
    if port is not None and (type(port) is not int or not 1 <= port <= 65535):
        return None
    if not isinstance(addrs, list) or len(addrs) > MAX_ADDRS or (addrs and port is None):
        return None
    if not all(isinstance(a, str) and ADDRESS.fullmatch(a) for a in addrs):
        return None
    out: dict = {"port": port, "addrs": addrs} if port is not None else {}
    iroh, relay = value.get("iroh"), value.get("relay")
    if iroh is not None:
        if not isinstance(iroh, str) or not IROH_ID.fullmatch(iroh):
            return None
        out["iroh"] = iroh
    if relay is not None:
        if not isinstance(relay, str) or not relay.startswith("https://") or len(relay) > 200 or CONTROL.search(relay):
            return None
        out["relay"] = relay
    return out if "port" in out or "iroh" in out else None


class Relay:
    """Terminals open now and the streams they're between: each frame from the app that opened one (its
    token's streams) goes to the node that holds it, and each from that node to that app. In this
    process's memory only: core runs one. (Terminals are added from a route's worker thread: `add` and
    `took` share a lock, and every look at them copies the list first.)"""

    def __init__(self, streams, db_path):
        self.streams = streams
        self.db_path = db_path
        self.live: dict[int, Live] = {}
        self.taken: dict[int, str] = {}       # terminal.open sent to a node before its terminal was added
        self.lock = threading.Lock()
        self.loop: asyncio.AbstractEventLoop | None = None
        self.restored = asyncio.Event()       # what the last core left open is back (run): claims wait for it

    def add(self, tid: int, member_id: int, token_id: int | None, machine: str, request_id: int,
            signed: bool = False, kind: str = "session") -> None:
        now = time.monotonic()
        with self.lock:
            self.live[tid] = Live(tid, member_id, token_id, machine, request_id, now, now,
                                  node=self.taken.pop(tid, None), signed=signed, kind=kind)

    def restore(self, rows: list[dict]) -> None:
        """At start (run): the terminals the last core had open wait for their nodes, as if each node had just
        left, and close as `core restarted` if none claims them."""
        now, wall = time.monotonic(), db.now()
        with self.lock:
            for r in rows:
                self.live[r["id"]] = Live(r["id"], r["member_id"], r["token_id"], r["machine"], r["request_id"] or 0,
                                          opened=now - max(0.0, wall - r["opened_at"]), seen=now, signed=r["signed"],
                                          apps_left=None if self._apps(r["token_id"]) else now, away=now,
                                          away_reason="core restarted", kind=r["kind"])

    def took(self, params: dict, conn_id: str) -> None:
        """A node stream was sent terminal.open: that node holds the terminal now."""
        tid = _id(params.get("terminal"))
        if tid is None:
            return
        with self.lock:
            if tid in self.live:
                self.live[tid].node = conn_id
            else:
                self.taken[tid] = conn_id

    def _apps(self, token_id: int | None) -> list:
        return [a for a in list(self.streams.apps.values()) if token_id is not None and a.token_id == token_id]

    async def _to_apps(self, t: Live, out: dict) -> None:
        for a in self._apps(t.token_id):
            if a.send is not None:
                await a.send(out)

    async def _to_node(self, t: Live, out: dict) -> None:
        node = self.streams.nodes.get(t.node) if t.node else None
        if node is not None and node.send is not None:
            await node.send(out)

    async def from_app(self, app, msg: dict) -> None:
        tid = _id(msg.get("id"))
        if tid is None:
            return                        # no id to answer about: dropped
        if tid not in self.live and not self.restored.is_set():
            try:                          # core just started: what the last one left open first
                await asyncio.wait_for(self.restored.wait(), CLAIM_SECONDS)
            except asyncio.TimeoutError:
                pass
        t = self.live.get(tid)
        if t is None or t.token_id is None or app.token_id != t.token_id:
            # not a terminal core holds for this app (closed, unknown, or another's): it hears so, rather than
            # typing into nothing (ttyapp, thread 6653 [7831]). Only to this stream: nobody else learns of it.
            if app.send is not None:
                await app.send({"t": "term_ctl", "id": f"term_{tid}", "op": "closed", "reason": "gone"})
            return
        got = frame(msg, APP_OPS)
        if got is None:
            return                        # not well formed, or not an app's op: dropped
        out = got[1]
        if t.away is not None:                # its node is away: held, not passed on (the app sends none)
            if out.get("op") == "close":
                reason = out["reason"] or "closed in the app"
                await self.close(t, reason, apps={**out, "op": "closed", "reason": reason})
            elif out.get("op") == "reattach":     # passed on once its node claims it; meanwhile the app waits
                t.reattach = True
                await self._to_apps(t, {"t": "term_ctl", "id": f"term_{t.id}", "op": "away"})
            return
        if t.signed and out.get("op") == "keys":
            return                        # a signed terminal's keys go inside its sealed frames (MB-269)
        t.seen = time.monotonic()
        if out["t"] == "term":
            t.up += _bytes(out["data"])
        await self._to_node(t, out)
        if out.get("op") == "close":
            reason = out["reason"] or "closed in the app"
            await self.close(t, reason, apps={**out, "op": "closed", "reason": reason})

    async def from_node(self, node, msg: dict) -> None:
        if msg.get("t") == "term_ctl" and msg.get("op") == "resume":
            await self.resume(node, msg.get("terminals"))
            return
        got = frame(msg, NODE_OPS)
        t = self.live.get(got[0]) if got else None
        if t is None or t.node != node.conn_id:
            return                        # not a terminal this node holds: dropped
        out = got[1]
        t.seen = time.monotonic()
        if out["t"] == "term":
            t.down += _bytes(out["data"])
        if out.get("op") == "direct" and "on" in out:
            t.direct = out["on"]
        if out.get("op") == "resumed":        # a reattach moved it on: never back to an epoch it has had
            if out["epoch"] <= t.epoch:
                return
            t.epoch = out["epoch"]
        if out.get("op") == "driver":         # kept for routing an agent's terminal.drive (the node decides)
            await asyncio.to_thread(self._driver, t.id, out["handle"], out["until"], out["mode"])
        if out.get("op") == "closed":         # what went on its direct paths, counted by the node
            t.up += out.pop("bytes_up", 0)
            t.down += out.pop("bytes_down", 0)
        await self._to_apps(t, out)
        if out.get("op") in ("closed", "close"):
            await self.close(t, out["reason"] or "closed on the node")

    async def close(self, t: Live, reason: str, *, node: dict | None = None, apps: dict | None = None) -> None:
        """Closed: whoever hasn't heard is told (node, apps: the frames to send), and it's recorded."""
        if self.live.pop(t.id, None) is None:
            return
        # recorded first, in a task of its own: the stream handler closing it (a node's that dropped) can be
        # cancelled while it tells the apps, and the close would never be recorded (a flaky test showed it)
        recorded = asyncio.ensure_future(asyncio.to_thread(self._record, t.id, reason, t.up, t.down))
        recorded.add_done_callback(lambda f: f.cancelled() or f.exception() is None or log.error(
            "terminal term_%d: recording its close failed: %s", t.id, f.exception()))
        if node:
            await self._to_node(t, node)
        if apps:
            await self._to_apps(t, apps)
        try:
            await asyncio.shield(recorded)
        except Exception:  # noqa: BLE001 - the record failing mustn't keep a terminal open (logged above)
            pass
        log.info("terminal term_%d on %s closed: %s", t.id, t.machine, reason)

    def _driver(self, tid: int, handle: str | None, until: int | None, mode: str | None) -> None:
        conn = db.connect(self.db_path)
        try:
            conn.execute("UPDATE terminals SET driver_id = ?, driver_until = ?, driver_mode = ? WHERE id = ?",
                         (names.member_number(conn, handle), until, mode, tid))
        finally:
            conn.close()

    def _record(self, tid: int, reason: str, up: int, down: int) -> None:
        conn = db.connect(self.db_path)
        try:
            record_close(conn, tid, reason, up, down)
        finally:
            conn.close()

    def close_now(self, tid: int, reason: str) -> None:
        """From a route's thread: close it now, its node told `close` and its apps `closed` with the reason, and
        return once it's recorded. One the relay doesn't hold (or before it runs) is only recorded."""
        t = self.live.get(tid)
        if t is not None and self.loop is not None:
            node = {"t": "term_ctl", "id": f"term_{tid}", "op": "close", "reason": reason}
            done = asyncio.run_coroutine_threadsafe(self.close(t, reason, node=node, apps={**node, "op": "closed"}),
                                                    self.loop)
            try:
                done.result(CLOSE_WAIT_SECONDS)
            except Exception:  # noqa: BLE001 - recorded below, whatever became of telling them
                log.exception("terminal term_%d: closing it (%s) failed", tid, reason)
        self._record(tid, reason, 0, 0)       # nothing to do once close has recorded it

    def ended(self, tid: int, reason: str) -> None:
        """From a request's thread: the node finished the terminal's job without saying so on the stream."""
        t = self.live.get(tid)
        if t is None or self.loop is None:
            return
        ctl = {"t": "term_ctl", "id": f"term_{tid}", "op": "closed", "reason": reason}
        self.loop.call_soon_threadsafe(lambda: asyncio.ensure_future(self.close(t, reason, apps=ctl)))

    async def node_gone(self, conn_id: str) -> None:
        """A node's stream dropped: its terminals wait RESUME_SECONDS for it to come back and claim them, and their
        apps hear they're away (docs/dev/terminals.md, Resume)."""
        now = time.monotonic()
        gone = [t for t in list(self.live.values()) if t.node == conn_id]
        for t in gone:
            t.node, t.away, t.away_reason, t.direct = None, now, "node gone", False
        # their apps told in a task of its own: the dropped node's handler, which calls this, is cancelled as it
        # goes, and would stop partway (as close's record once did)
        told = asyncio.ensure_future(self._tell_away(gone))
        told.add_done_callback(lambda f: f.cancelled() or f.exception() is None or log.error(
            "telling apps their terminals are away failed: %s", f.exception()))

    async def _tell_away(self, gone: list[Live]) -> None:
        for t in gone:
            if t.away is not None:
                await self._to_apps(t, {"t": "term_ctl", "id": f"term_{t.id}", "op": "away"})

    def node_back(self, node) -> None:
        """A node said hello: its machine's waiting terminals are claimed within CLAIM_SECONDS, or close."""
        if self.loop is None or not node.machine:
            return
        back = time.monotonic()
        self.loop.call_later(CLAIM_SECONDS, lambda: asyncio.ensure_future(self._unclaimed(node.machine, back)))

    async def _unclaimed(self, machine: str, before: float) -> None:
        for t in [t for t in list(self.live.values())
                  if t.machine == machine and t.away is not None and t.away <= before]:
            await self._lost(t)

    async def _lost(self, t: Live) -> None:
        await self.close(t, t.away_reason, apps={"t": "term_ctl", "id": f"term_{t.id}", "op": "closed",
                                                  "reason": t.away_reason})

    async def resume(self, node, claims) -> None:
        """A node back on the stream names the terminals it still has (`term_ctl resume`, straight after its hello),
        each with the epoch it now seals with. Each one waiting for that machine, from a node bound to it, is its
        again, and the apps hear `resumed` with the epoch; any other gets `close`. The machine's waiting ones it
        didn't name close."""
        if not isinstance(claims, list):
            return
        try:                                  # a node back straight after core's start: its terminals first
            await asyncio.wait_for(self.restored.wait(), CLAIM_SECONDS)
        except asyncio.TimeoutError:
            pass
        now = time.monotonic()
        for claim in claims[:MAX_CLAIMS]:
            if not isinstance(claim, dict):
                continue
            t = self.live.get(_id(claim.get("id")))
            epoch = claim.get("epoch")
            ok = (t is not None and t.away is not None and node.bound and node.machine == t.machine
                  and OPEN_KIND in node.kinds and type(epoch) is int and t.epoch < epoch < 1 << 32)
            if not ok:
                if _id(claim.get("id")) is not None:
                    await node.send({"t": "term_ctl", "id": claim["id"], "op": "close", "reason": "not held"})
                continue
            t.node, t.away, t.epoch, t.seen = node.conn_id, None, epoch, now
            log.info("terminal term_%d on %s: claimed again by %s (epoch %d)", t.id, t.machine, node.name, epoch)
            await self._to_apps(t, {"t": "term_ctl", "id": f"term_{t.id}", "op": "resumed", "epoch": epoch})
            if t.reattach:                    # its app came back while it was away: now the node redraws it
                t.reattach = False
                await self._to_node(t, {"t": "term_ctl", "id": f"term_{t.id}", "op": "reattach"})
        await self._unclaimed(node.machine, now)

    def app_left(self, token_id: int | None) -> None:
        """One of an app's streams closed: if it has none left, its terminals close soon."""
        if not self._apps(token_id):
            now = time.monotonic()
            for t in list(self.live.values()):
                if t.token_id == token_id and t.apps_left is None:
                    t.apps_left = now

    def app_back(self, token_id: int | None) -> None:
        for t in list(self.live.values()):
            if t.token_id == token_id:
                t.apps_left = None

    async def sweep_once(self) -> None:
        now = time.monotonic()
        for t in list(self.live.values()):
            ctl = {"t": "term_ctl", "id": f"term_{t.id}", "op": "close"}
            shell = t.kind == "shell"         # waits for its app, however long it's away (reattach)
            idle = not shell and not t.direct and now - t.seen >= IDLE_SECONDS     # a direct one's frames never reach core
            longest = SHELL_MAX_SECONDS if shell else MAX_SECONDS
            if t.away is not None and now - t.away >= RESUME_SECONDS:
                await self._lost(t)
            elif idle or (longest is not None and now - t.opened >= longest):
                why = "idle" if idle else "too long"
                await self.close(t, why, node={**ctl, "reason": why}, apps={**ctl, "reason": why})
            elif not shell and t.apps_left is not None and now - t.apps_left >= APP_GRACE_SECONDS:
                await self.close(t, "app gone", node={**ctl, "reason": "app gone"})
            elif t.node is None and t.away is None and now - t.opened >= UNTAKEN_SECONDS:
                await self.close(t, "no node took it", apps={**ctl, "op": "closed", "reason": "no node took it"})

    async def run(self, changes) -> None:
        """For core's whole life (app.py's lifespan): what a core before this one left open waits for its nodes'
        claims; then unclaimed, idle and too-long terminals close, and those whose apps have gone."""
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
                log.info("%d terminal(s) left open by the last core wait for their nodes", len(rows))
        except Exception:  # noqa: BLE001
            log.exception("restoring terminals left open failed")
        self.restored.set()
        while not changes.closing:
            try:
                await self.sweep_once()
            except Exception:  # noqa: BLE001 - one bad pass mustn't stop the sweep
                log.exception("terminal sweep failed")
            await asyncio.sleep(SWEEP_SECONDS)
