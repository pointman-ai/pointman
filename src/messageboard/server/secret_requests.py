"""An agent asking for a secret it needs (MB-67; James, thread 2332 [2332], loupe [2333]).

An agent never asks for a key in a post, where it would be pasted into the thread. It calls
`request_secret(name, why, thread_id)`: a post in its thread, @mentioning the workspace's owners, with
`secret_request` {name, why, by, status} that the apps draw as a card with "Add it", and in their Needs
you until they reply. "Add it" opens the app's sheet, which stores the secret sealed on the device
(POST …/secrets with `request`, MB-62). When that version goes live, the agent is given access, the
card says who stored it, and a reply from them @mentions the agent, which wakes it to carry on.
"""

from __future__ import annotations

from . import board, db, mcp_access, vault


def request(conn, agent_id: int, name: str, why: str, thread_id: int) -> int:
    """The agent's request, as a post in its thread (inside the caller's transaction). Returns its id."""
    agent = board.member(conn, agent_id)
    if agent["kind"] != "agent":
        raise board.BoardError("request_secret is for agents; a person adds a secret with /secrets add in the apps")
    name = str(name or "").strip()
    if not vault.ITEM_NAME.match(name):
        raise board.BoardError("name: what the secret is called in the vault, like GRAFANA_API_KEY "
                               "(letters, digits, _ . -)")
    if vault.may_use_item(conn, name, agent_id) and vault.current(conn, name) is not None:
        raise board.BoardError(f"you have {name} already: save_secret or use_secret it by name")
    why = " ".join(str(why or "").split())[:300]
    if not why:
        raise board.BoardError("why: what you need it for, in a line")
    root = board.message(conn, thread_id)
    owners = mcp_access.owners(conn, agent_id)
    who = " ".join(f"@{o['handle']}" for o in owners)
    text = (f"{who} I need **{name}**: {why}\n\nAdd it with the card here. It's sealed on your device, and I "
            "never see it.")
    mid = board.post(conn, root["channel_id"], agent_id, text, thread_id=root["thread_id"] or root["id"])
    meta = db.loads(board.message(conn, mid)["meta"], {}) or {}
    meta["secret_request"] = {"name": name, "why": why, "by": agent["handle"], "status": "open"}
    meta["needs"] = sorted(o["id"] for o in owners)        # in their Needs you until they reply here
    conn.execute("UPDATE messages SET meta = ? WHERE id = ?", (db.dumps(meta), mid))
    return mid


def check(conn, post_id: int, name: str) -> None:
    """A store answering a request: it must be an open request, for this name."""
    m = conn.execute("SELECT meta, deleted FROM messages WHERE id = ?", (post_id,)).fetchone()
    req = (db.loads(m["meta"], {}) or {}).get("secret_request") if m and not m["deleted"] else None
    if not req:
        raise board.BoardError("request: that post isn't an agent's request for a secret")
    if req["status"] != "open":
        raise board.BoardError(f"that request is {req['status']} already")
    if req["name"] != name:
        raise board.BoardError(f"that request is for {req['name']}, not {name}")


def answered(conn, secret, by: int) -> int | None:
    """A version answering a request went live (inside the caller's transaction): the asker is given
    access, the card says who stored it, and a reply from them @mentions the asker. Returns the reply."""
    post_id = secret["message_id"]
    m = board.message(conn, post_id) if post_id else None
    meta = db.loads(m["meta"], {}) or {} if m else {}
    req = meta.get("secret_request")
    if not req or req["status"] != "open" or req["name"] != secret["item"]:
        return None
    asker = board.member_by_handle(conn, req["by"])
    if asker is None:
        return None
    vault.give(conn, secret["item"], asker["id"], by)
    who = board.member(conn, by)["handle"]
    req.update(status="stored", stored_by=who, version=secret["version"])
    conn.execute("UPDATE messages SET meta = ? WHERE id = ?", (db.dumps(meta), post_id))
    return board.post(conn, m["channel_id"], by,
                      f"@{req['by']} **{req['name']}** is in the vault for you: save_secret or use_secret it "
                      "by name.", thread_id=m["thread_id"] or m["id"])


def out(meta: dict) -> dict | None:
    """A post's request, for PostOut: {name, why, by, status, stored_by}."""
    req = (meta or {}).get("secret_request")
    if not req:
        return None
    return {"name": req["name"], "why": req["why"], "by": req["by"], "status": req["status"],
            "stored_by": req.get("stored_by")}
