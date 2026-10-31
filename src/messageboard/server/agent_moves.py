"""Moving an agent between nodes (`pointman agents move <name> --node <machine>`, #board-eng [9510], [9519]).

A move within one machine is one `agents.move` job for its node, which ends the session where it runs, resumes it
in a terminal of the node's own and registers it (v1/agents.py). Between two machines it's two jobs:

1. **The source's** (S): params as a move's, plus `to` (the destination D), `to_key` (D's approved X25519 key,
   the one secrets are sealed to) and `to_folder` (the folder asked for there, or null). S's node ends the session,
   compresses the conversation and seals it to `to_key`, and offers it on its own iroh endpoint (ALPN
   `pointman/move/1`, node/src/moveoffer.rs): it never goes through core, which is far from both (thread 7940
   [9772]). Its result is `{sealed, size, offer: {iroh, relay, addrs}, folder, home, session_id}`: the sealed
   file's sha256 and size, where it's offered, and where it ran on S.
2. **The destination's** (D), made in the same transaction that takes job 1's result (`ended`), as the same
   person: params as a move's, plus `from` (S), `conversation: {sha256, size, iroh, relay, addrs}` (job 1's
   offer), `from_folder`, `from_home` and `folder` (job 1's `to_folder`). D's node fetches it from S's, checks its
   sha256, opens it, resumes the conversation in a terminal of its own and registers the agent with this job. Job 1's result gets
   `next`: job 2's id, so the CLI follows both. A dry run chains too, with no conversation: D's node says what it
   would do.

If job 1 fails there's no job 2 (and S's node resumes the agent itself if it had ended it); if job 2 fails or is
cancelled, the conversation is still on S (it was copied), the agent is still registered there, and core queues
job 3 for S (`back`): a move within S, which resumes it in S's node. A failed move leaves the agent running where
it was (James, #board-eng [9753]). While either is queued or running, core wakes the agent nowhere (`moving`). An agent with
a token of its own gets a fresh one for D's node while job 2 runs (`mint`); its old ones are revoked once job 2 is
done, and the fresh one if it isn't.
"""

from __future__ import annotations

import re

from ..typed import jobparams
from . import admin, db, names

KIND = "agents.move"
OPEN = ("queued", "running")
ENDED = ("done", "failed", "cancelled")
SHA256 = re.compile(r"[0-9a-f]{64}")
IROH_ID = re.compile(r"[0-9a-f]{64}")
SETTINGS = ("handle", "session_id", "dry_run", "model", "mcp", "mcp_servers", "mcp_records", "permissions",
            "signed")


def first_of_two(params: dict) -> bool:
    """Job 1 of a move between machines: S's, which sends the conversation on (it never registers)."""
    return bool(params.get("to_key"))


def second_of_two(params: dict) -> bool:
    """Job 2: D's, which takes the conversation in and registers the agent there."""
    return "conversation" in params


def moving(conn) -> set[str]:
    """The handles with a move queued or running, on any machine: core wakes none of them (waking.tick)."""
    return {h for (p,) in conn.execute(f"""SELECT params FROM requests WHERE kind = ?
                                           AND status IN ({','.join('?' * len(OPEN))})""", (KIND, *OPEN))
            if isinstance(h := (db.loads(p, {}) or {}).get("handle"), str)}


def token_name(handle: str, job_id: int) -> str:
    """The fresh token's name for D's node: one per job 2, so it's minted once."""
    return f"move-{handle}-{job_id}"


def mint(conn, handle: str, job_id: int) -> str | None:
    """A fresh token for the agent, for D's node while job 2 runs; None once this job has had one."""
    name = token_name(handle, job_id)
    if conn.execute("SELECT 1 FROM tokens WHERE name = ?", (name,)).fetchone():
        return None
    return admin.create_token(conn, name, "member", handle)


def ended(conn, job_id: int) -> None:
    """A move's job just ended (inside the transaction that took its status and result). Job 1 done: job 2 for D,
    and `next` in job 1's result; job 1 done without a sealed conversation it offers is failed instead. Job 2
    done, with the agent registered there: its old tokens go, if D's node took a fresh one; else the fresh one goes."""
    job = conn.execute(f"{names.JOBS} WHERE id = ?", (job_id,)).fetchone()
    params = db.loads(job["params"], {}) or {}
    if first_of_two(params) and job["status"] == "done":
        _next(conn, job, params)
    elif second_of_two(params):
        fresh = token_name(params.get("handle") or "", job["id"])
        there = conn.execute(f"""SELECT 1 FROM tokens t JOIN agent_settings s ON s.member_id = t.member_id
                                WHERE t.name = ? AND {names.machine_is('s.machine_id')}""", (fresh,
                                                                                             job["machine"])).fetchone()
        if job["status"] != "done" or not there:
            # not moved: the fresh token goes, and the old ones keep working where it still is
            conn.execute("DELETE FROM tokens WHERE name = ?", (fresh,))
            if job["status"] != "done" and not params.get("dry_run"):
                _back(conn, job, params)
        else:
            # registered there with it: the old ones go
            conn.execute("""DELETE FROM tokens WHERE name != ? AND member_id =
                            (SELECT member_id FROM tokens WHERE name = ?)""", (fresh, fresh))


def _records(conn, job, params: dict, machine) -> list[dict]:
    """The workspace's MCP servers the agent has on the machine a job runs on, its secrets sealed to that one."""
    from . import mcp_servers

    return mcp_servers.for_agent(conn, job["workspace_id"], params.get("handle") or "", machine)


def _back(conn, job, params: dict) -> None:
    """Job 2 failed: job 3 for S, a move within S, which resumes the agent in S's node from its own copy of the
    conversation (S ended it for job 1). Made once per job 2; S is `from`."""
    source = params.get("from")
    if not isinstance(source, str) or not source or not params.get("session_id"):
        return
    back = {**{k: params.get(k) for k in SETTINGS}, "dry_run": False, "folder": params.get("from_folder"),
            "back_from": job["id"], "mcp_records": _records(conn, job, params, source)}
    if conn.execute("SELECT 1 FROM requests WHERE kind = ? AND params::jsonb ->> 'back_from' = ?",
                    (KIND, str(job["id"]))).fetchone():
        return
    try:
        number = names.known_machine(conn, source)
    except names.NotFound:                  # S renamed since the move began: job 2's failure stands, nothing resumes
        return
    t = db.now()
    conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine_id, workspace_id, created_at,
                                          updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)""",
                 (KIND, db.dumps(jobparams.params(KIND, back)), job["created_by"], job["member_id"], number,
                  job["workspace_id"], t, t))


def _offered(result: dict) -> tuple[dict | None, str | None]:
    """Job 1's sealed conversation as job 2's `conversation`, `{sha256, size, iroh, relay, addrs}`; else why not."""
    sha, size, offer = result.get("sealed"), result.get("size"), result.get("offer")
    if not (isinstance(sha, str) and SHA256.fullmatch(sha)):
        return None, "its result has no sealed conversation (sealed: its sha256)"
    if not (isinstance(size, int) and not isinstance(size, bool) and size > 0):
        return None, "its result doesn't say the sealed conversation's size"
    offer = offer if isinstance(offer, dict) else {}
    iroh, relay, addrs = offer.get("iroh"), offer.get("relay"), offer.get("addrs")
    if not (isinstance(iroh, str) and IROH_ID.fullmatch(iroh) and (relay is None or isinstance(relay, str))
            and isinstance(addrs, list) and all(isinstance(a, str) for a in addrs)):
        return None, f"the sealed conversation {sha[:12]}… isn't offered (offer: its node's iroh ID, relay, addrs)"
    return {"sha256": sha, "size": size, "iroh": iroh, "relay": relay, "addrs": addrs}, None


def _next(conn, job, params: dict) -> None:
    result = db.loads(job["result"], {}) or {}
    result = result if isinstance(result, dict) else {}
    if result.get("next"):
        return
    conversation, why = _offered(result)
    why = None if params.get("dry_run") else why
    try:
        to = names.known_machine(conn, params.get("to"))
    except names.NotFound as e:             # D's name when the move began is no machine's now (renamed since)
        to, why = None, str(e)
    if why:
        conn.execute("UPDATE requests SET status = 'failed', message = ?, updated_at = ? WHERE id = ?",
                     (f"@{params.get('handle')} not moved to {params.get('to')}: {why}", db.now(), job["id"]))
        return
    text = lambda k: v if isinstance(v := result.get(k), str) and v else None      # noqa: E731
    nxt = {**{k: params.get(k) for k in SETTINGS}, "session_id": text("session_id") or params.get("session_id"),
           "folder": params.get("to_folder"), "from": job["machine"], "conversation": conversation,
           "from_folder": text("folder"), "from_home": text("home"),
           "mcp_records": _records(conn, job, params, params.get("to"))}
    t = db.now()
    rid = conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine_id, workspace_id,
                                                created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)
                          RETURNING id""",
                       (KIND, db.dumps(jobparams.params(KIND, nxt)), job["created_by"], job["member_id"], to,
                        job["workspace_id"], t, t)).fetchone()[0]
    from .v1.common import encode      # (v1's routers import this module)
    conn.execute("UPDATE requests SET result = ? WHERE id = ?",
                 (db.dumps({**result, "next": encode("job", rid)}), job["id"]))
