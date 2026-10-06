"""Who may use a stored secret, changed after it's stored (MB-243; James, thread 649 [3401]): an agent
couldn't use DEER_API_KEY because James had stored it for himself, and only an agent's own request card
(secret_requests.on_decided) could add someone to an item's list.

A post in a thread that's `/secrets allow <name> @who…` puts them on the list, and `/secrets disallow
<name> @who…` takes them off. As with /pin, the post becomes a note of it, and one that gives access
@mentions who got it, which wakes an agent to use_secret or save_secret it. `PUT` and `DELETE
…/secrets/{name}/access/{handle}` do the same without a post (`pointman secrets allow|disallow`).

Only a person changes a list: whoever stored the item, or an owner or admin of its workspace. A posted
`/secrets add` is refused, so a value is never posted: the apps open a sheet for it, and the CLI has
`pointman secrets add`.
"""

from __future__ import annotations

from . import audit, board, secret_requests, vault

USAGE = "/secrets allow <name> @who… · /secrets disallow <name> @who…"


def parse(text: str) -> tuple[str, str, list[str]] | None:
    """'/secrets allow DEER_API_KEY @spark-triage' -> ('allow', 'DEER_API_KEY', ['spark-triage']);
    None if the post isn't /secrets."""
    parts = (text or "").strip().split()
    if not parts or parts[0].lower() != "/secrets":
        return None
    action = parts[1].lower() if len(parts) > 1 else ""
    if action == "add":
        raise board.BoardError("/secrets add opens the app's sheet, so the value is never posted: pick it from "
                               "the \"/\" menu, or run `pointman secrets add` in a terminal")
    if action not in ("allow", "disallow") or len(parts) < 4 or not all(h.startswith("@") for h in parts[3:]):
        raise board.BoardError(f"usage: {USAGE}")
    return action, parts[2], list(dict.fromkeys(h.lstrip("@").lower() for h in parts[3:]))


def may_change(conn, name: str, member_id: int) -> None:
    """Raise unless this member may change who uses the item: a person who stored it, or an owner or
    admin of its workspace."""
    it = vault.item(conn, name)
    if it is None or it["revoked_at"] is not None:
        raise board.BoardError(f"there's no {name} in the vault")
    who = board.member(conn, member_id)
    role = conn.execute("SELECT role FROM workspace_members WHERE workspace_id = ? AND member_id = ?",
                        (it["workspace_id"], member_id)).fetchone()
    if who["kind"] != "human" or not (it["created_by"] == member_id
                                      or (role is not None and role["role"] in ("owner", "admin"))):
        raise board.BoardError(f"only whoever stored {name}, or an owner or admin, changes who may use it "
                               "(an agent asks with request_secret)")


def allow(conn, name: str, handle: str, p, how: str) -> bool:
    """Put @handle on the item's list, as principal `p` (inside the caller's transaction). True if it
    wasn't on it."""
    m = board.member_by_handle(conn, handle.lstrip("@").lower())
    if m is None:
        raise board.BoardError(f"there's no @{handle.lstrip('@')}")
    if secret_requests.shared(conn, m["id"]):
        raise board.BoardError(f"@{m['handle']} is shared by sessions with no name of their own, so it's "
                               "never given a secret")
    added = vault.give(conn, name, m["id"], p.member_id)
    if added:
        audit.by(conn, p, "secret.access_given", name, {"to": m["handle"], "how": how},
                 vault.item(conn, name)["workspace_id"])
    return added


def disallow(conn, name: str, handle: str, p, how: str) -> None:
    """Take @handle off the item's list, as principal `p` (inside the caller's transaction)."""
    m = board.member_by_handle(conn, handle.lstrip("@").lower())
    if m is None:
        raise board.BoardError(f"there's no @{handle.lstrip('@')}")
    vault.take_away(conn, name, m["id"], p.member_id, "@" + board.member(conn, p.member_id)["handle"])
    audit.by(conn, p, "secret.access_removed", name, {"from": m["handle"], "how": how},
             vault.item(conn, name)["workspace_id"])


def run(conn, p, text: str, *, thread_id: int | None) -> int | None:
    """A post by principal `p` that's /secrets allow or disallow does that, and is posted as a note of
    it: returns the note's id, or None if the text is an ordinary post. Inside the caller's transaction."""
    parsed = parse(text)
    if parsed is None:
        return None
    if thread_id is None:
        raise board.BoardError("/secrets goes in a thread: reply with it there, so whoever it's for sees it")
    action, name, handles = parsed
    may_change(conn, name, p.member_id)
    root = board.message(conn, thread_id)
    root_id = root["thread_id"] or root["id"]
    if action == "allow":
        for h in handles:
            allow(conn, name, h, p, "/secrets allow")
        who = ", ".join(f"@{h}" for h in handles)
        body = (f"🔑 {who} may use **{name}** now. `use_secret(\"{name}\")` hands it to one command, or "
                f"`save_secret(\"{name}\", path)` writes it to a file on your machine, without showing it to you.")
    else:
        for h in handles:
            disallow(conn, name, h, p, "/secrets disallow")
        body = f"🔑 {', '.join(handles)} can't use **{name}** any more."
    return board.post(conn, root["channel_id"], p.member_id, body, thread_id=root_id,
                      meta={"secret_access_change": {"action": action, "name": name, "who": handles}})
