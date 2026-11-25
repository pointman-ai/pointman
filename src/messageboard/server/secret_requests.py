"""An agent asking for a secret it needs (MB-67; James, thread 2332 [2332], loupe [2333]).

An agent never asks for a key in a post, where it would be pasted into the thread. It calls
`ask_secret(secret, why, thread)`: a post in its thread, @mentioning the workspace's owners, with
`secret_request` {name, why, by, status} that the apps draw as a card with "Add it", and in their Needs
you until they reply. "Add it" opens the app's sheet, which stores the secret sealed on the device
(POST …/secrets with `request`, MB-62). When that version goes live, the agent is given access, the
card says who stored it, and a reply from them @mentions the agent, which wakes it to carry on.

A secret that's in the vault already, but not shared with the agent (James stored GRAFANA_API_KEY for
shipwright, thread 2318 [2980]), isn't asked for again: the request is a decision for whoever stored it
(or the workspace's owners and admins), "Let @agent use it" or "Not now". Allowed, the agent is on the
item's access list, and the answer @mentions it, which wakes it to use_secret or save_secret it.

A login with several values (MB-926; James, thread 40337 [56910]: a form's fields should be what the agent asks
for): the agent names them in `fields`, {name, title?, plain?, optional?}, at most 12. They're kept as
`secret_request.fields`, and the card's Add it opens the open form with those rows first; the item is sealed as one
record, {"kind":"env","vars":{NAME: value},"plain":[shown names]}, as an extension's open form seals it. Stored, it
isn't shared with the asker: its extension reads it on its node, as it does one the person added themselves, and the
form tells them a hidden value is never shown to the agent. An agent that needs the values asks again, which is the
"Let @agent use it" decision, the person's explicit yes.
"""

from __future__ import annotations

import re

from . import audit, board, db, decisions, mcp_access, vault

GIVE = "Let @{handle} use it"
NOT_NOW = "Not now"
FIELD_NAME = re.compile(r"[A-Z][A-Z0-9_]{0,63}")    # as an extension's form's (manifest.py's CredentialField)
MAX_FIELDS = 12


def fields_of(raw) -> list[dict]:
    """The values an agent asks for by name (MB-926), checked: [{name, title?, plain, optional}], names as a form's
    (URL, EMAIL), each once, at most 12. `plain` and `optional` only on a real true, so a field nobody marked is
    hidden and required."""
    if not raw:
        return []
    if not isinstance(raw, list):
        raise board.BoardError("fields: a list of {name, title?, plain?, optional?}")
    if len(raw) > MAX_FIELDS:
        raise board.BoardError(f"fields: at most {MAX_FIELDS}")
    out, seen = [], set()
    for f in raw:
        name = f.get("name") if isinstance(f, dict) else None
        if not isinstance(name, str) or not FIELD_NAME.fullmatch(name):
            raise board.BoardError(f"fields: {name!r} isn't a name like URL, EMAIL or PASSWORD (capitals, digits "
                                   "and _, starting with a capital)")
        if name in seen:
            raise board.BoardError(f"fields: {name} appears twice")
        seen.add(name)
        title = f.get("title")
        if title is not None and (not isinstance(title, str) or not title.strip() or len(title) > 80):
            raise board.BoardError(f"fields: {name}'s title is 1 to 80 characters")
        field = {"name": name, "plain": f.get("plain") is True, "optional": f.get("optional") is True}
        if title is not None:
            field["title"] = title.strip()
        out.append(field)
    return out


def request(conn, agent_id: int, name: str, why: str, thread_id: int, fields=None, title: str | None = None) -> int:
    """The agent's request, as a post in its thread (inside the caller's transaction). Returns its id. `fields`:
    the values it needs by name, for a login with several (fields_of). `title`: what the form is called (MB-935)."""
    agent = board.member(conn, agent_id)
    if agent["kind"] != "agent":
        raise board.BoardError("ask_secret is for agents; a person adds a secret with /secrets add in the apps")
    if shared(conn, agent_id):
        raise board.BoardError(f"you're posting as @{agent['handle']}, which other sessions share: a secret given "
                               "to it is everyone's. Ask under your own name (update_me(handle=…)), then ask again")
    name = str(name or "").strip()
    if not vault.ITEM_NAME.match(name):
        raise board.BoardError("name: what the secret is called in the vault, like GRAFANA_API_KEY "
                               "(letters, digits, _ . -)")
    if vault.may_use_item(conn, name, agent_id) and vault.current(conn, name) is not None:
        raise board.BoardError(f"you have {name} already: save_secret or use_secret it by name")
    why = " ".join(str(why or "").split())[:300]
    if not why:
        raise board.BoardError("why: what you need it for, in a line")
    asked = fields_of(fields)
    root = board.message(conn, thread_id)
    stored = vault.item(conn, name)
    if stored is not None and stored["revoked_at"] is None and vault.current(conn, name) is not None:
        return _ask_to_use(conn, agent, name, why, root)
    owners = mcp_access.owners(conn, agent_id)
    who = " ".join(f"@{o['handle']}" for o in owners)
    values = f" ({', '.join(f['name'] for f in asked)})" if asked else ""
    text = (f"{who} I need **{name}**{values}: {why}\n\nAdd it with the card here. It's sealed on your device, and "
            "I never see it.")
    mid = board.post(conn, root["channel_id"], agent_id, text, thread_id=root["thread_id"] or root["id"])
    meta = db.loads(board.message(conn, mid)["meta"], {}) or {}
    meta["secret_request"] = {"name": name, "why": why, "by": agent["handle"], "status": "open"}
    if asked:
        meta["secret_request"]["fields"] = asked
    if title := " ".join(str(title or "").split())[:80]:
        meta["secret_request"]["title"] = title
    meta["needs"] = sorted(o["id"] for o in owners)        # a card: in their Needs you until they reply here
    conn.execute("UPDATE messages SET meta = ? WHERE id = ?", (db.dumps(meta), mid))
    from ..typed import blockrows   # (it imports this module's importers) its Ask block's row
    blockrows.carded(conn, mid, "secret")
    return mid


def _ask_to_use(conn, agent, name: str, why: str, root) -> int:
    """A decision for whoever stored the item: let the agent use it, or not now."""
    by = board.member(conn, vault.item(conn, name)["created_by"])
    deciders = [dict(by)] if by["kind"] == "human" else mcp_access.owners(conn, agent["id"])
    who = " ".join(f"@{d['handle']}" for d in deciders)
    text = (f"{who} may I use **{name}**? {why}\n\nIt stays sealed: I'd use it on my machine with use_secret "
            "and never see it.")
    mid = board.post(conn, root["channel_id"], agent["id"], text, thread_id=root["thread_id"] or root["id"])
    meta = db.loads(board.message(conn, mid)["meta"], {}) or {}
    meta["secret_access"] = {"agent": agent["id"], "name": name}       # before attach, which reads it
    conn.execute("UPDATE messages SET meta = ? WHERE id = ?", (db.dumps(meta), mid))
    decisions.attach(conn, mid, [GIVE.format(handle=agent["handle"]), NOT_NOW], None)
    return mid


def shared(conn, member_id: int) -> bool:
    """A member other sessions post through (the board's fallback @claude, whose token every unnamed
    session uses): what it's given, they all have. It never asks for, or is given, a secret."""
    return conn.execute("SELECT 1 FROM members WHERE parent_id = ? LIMIT 1", (member_id,)).fetchone() is not None


def on_decided(conn, message_id: int, member_id: int, choice: int | None) -> bool:
    """A decision was answered or settled: if it's an agent asking to use a stored secret, allowed
    (option 1) by a person who stored it or is an owner or admin of the agent's workspace, the agent
    goes on its access list. Returns whether it did."""
    ask = (db.loads(board.message(conn, message_id)["meta"], {}) or {}).get("secret_access")
    if not ask or choice != 1:
        return False
    it = vault.item(conn, ask["name"])
    who = board.member(conn, member_id)
    ws = audit.workspace_of(conn, ask["agent"])
    role = conn.execute("SELECT role FROM workspace_members WHERE workspace_id = ? AND member_id = ?",
                        (ws, member_id)).fetchone()
    may = (it is not None and it["revoked_at"] is None and who["kind"] == "human" and not shared(conn, ask["agent"])
           and (it["created_by"] == member_id or (role is not None and role["role"] in ("owner", "admin"))))
    if not may or not vault.give(conn, ask["name"], ask["agent"], member_id):
        return False
    audit.record(conn, member_id, "secret.access_given", ask["name"],
                 {"to": board.member(conn, ask["agent"])["handle"], "how": "decision"}, workspace_id=ws)
    return True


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
    access (not for an ask with `fields`: that's a login for an extension, which reads it on its node), the card says
    who stored it, and a reply from them @mentions the asker. Returns the reply."""
    post_id = secret["message_id"]
    m = board.message(conn, post_id) if post_id else None
    meta = db.loads(m["meta"], {}) or {} if m else {}
    req = meta.get("secret_request")
    if not req or req["status"] != "open" or req["name"] != secret["item"]:
        return None
    asker = board.member_by_handle(conn, req["by"])
    if asker is None:
        return None
    for_extension = bool(req.get("fields"))
    if not for_extension:
        vault.give(conn, secret["item"], asker["id"], by)
    who = board.member(conn, by)["handle"]
    req.update(status="stored", stored_by=who, version=secret["version"])
    conn.execute("UPDATE messages SET meta = ? WHERE id = ?", (db.dumps(meta), post_id))
    # under the card, in its side thread (its own when it's in the main stream; James, 649 [35011], MB-866)
    under = {} if m["deleted"] else {"reply_to": post_id, "side_of": m["side_of"] or m["id"]}
    text = (f"@{req['by']} **{req['name']}** is in the vault for its extension: use it by its label (browser.run's "
            "login). It isn't shared with you; ask_secret it again if you need the values yourself."
            if for_extension else
            f"@{req['by']} **{req['name']}** is in the vault for you: save_secret or use_secret it by name.")
    if note := (secret["text"] or "").strip():     # this form's "When to use" (MB-935), not one the item had before
        text += f"\n\nWhen to use it: {note}"
    return board.post(conn, m["channel_id"], by, text, thread_id=m["thread_id"] or m["id"], **under)


def out(meta: dict) -> dict | None:
    """A post's request, for PostOut: {name, why, by, status, stored_by, fields, title}."""
    req = (meta or {}).get("secret_request")
    if not req:
        return None
    return {"name": req["name"], "why": req["why"], "by": req["by"], "status": req["status"],
            "stored_by": req.get("stored_by"), "fields": req.get("fields") or [], "title": req.get("title")}
