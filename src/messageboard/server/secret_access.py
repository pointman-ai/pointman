"""Who may use a stored secret, changed after it's stored (MB-243; James, thread 649 [3401]): an agent
couldn't use DEER_API_KEY because James had stored it for himself, and only an agent's own request card
(secret_requests.on_decided) could add someone to an item's list.

A post in a thread that's `/secrets allow <name> @who…` puts them on the list, and `/secrets disallow
<name> @who…` takes them off. As with /pin, the post becomes a note of it, and one that gives access
@mentions who got it, which wakes an agent to use_secret or save_secret it. `PUT` and `DELETE
…/secrets/{name}/access/{handle}` do the same without a post (`pointman secrets allow|disallow`).

Only a person changes a list: whoever stored the item, or an owner or admin of its workspace.

A value is never posted (James, thread 7431 [13773]): it's sealed where it's typed (the apps' form, `pointman secrets
add`), and `/secrets add NAME pointman://secret/NAME` is what's sent in its place, kept as the poster's post, a pointer
to it in the thread. Any other value is refused, and never repeated back. `/secrets list` and `remove` are run, not
posted (v1/commands.py).

`/secrets share NAME` in a thread posts that pointer again, as `/secrets share NAME pointman://secret/NAME`, for one
that's stored already (James, thread 649 [15747]): the apps draw it as the chip a tap reveals and copies, for whoever
may use it. As with add, only if the poster may use it, and the value is never touched. It was `/secrets get` until
the typed get took that name (TYPES-8): a post of that still makes the chip, for the apps that post it.
"""

from __future__ import annotations

from . import audit, board, secret_requests, vault

USAGE = "/secrets add <name> pointman://secret/<name> · /secrets share <name>"
POINTER = "pointman://secret/"
# what a value typed into a /secrets add is told: nothing of what was typed is in it
NOT_A_POST = ("a secret's value goes in the vault, not a post: the apps' form, or `pointman secrets add NAME` in a "
              "terminal, seals it on your device and sends `/secrets add NAME pointman://secret/NAME` in its place")
IN_A_THREAD = "/secrets goes in a thread: reply with it there, so whoever it's for sees it"


def parse(text: str) -> tuple[str, str | None, list[str]] | None:
    """'/secrets allow DEER_API_KEY @spark-triage' -> ('allow', 'DEER_API_KEY', ['spark-triage']); '/secrets add
    KEY pointman://secret/KEY' -> ('add', 'KEY', []); '/secrets share KEY' (or with its pointer after; or get, as it
    was) -> ('share', 'KEY', []); '/secrets list' -> ('list', None, []); None if the post isn't /secrets. A value
    where the pointer goes is refused (NOT_A_POST)."""
    parts = (text or "").strip().split()
    if not parts or parts[0].lower() != "/secrets":
        return None
    action = parts[1].lower() if len(parts) > 1 else ""
    if action == "add":
        if len(parts) == 4 and parts[3] == POINTER + parts[2]:
            return "add", parts[2], []
        raise board.BoardError(NOT_A_POST)
    if action in ("share", "get") and (len(parts) == 3 or (len(parts) == 4 and parts[3] == POINTER + parts[2])):
        return "share", parts[2], []
    if action == "list" and len(parts) == 2:
        return "list", None, []
    if action == "remove" and len(parts) == 3:
        return "remove", parts[2], []
    if action not in ("allow", "disallow") or len(parts) < 4 or not all(h.startswith("@") for h in parts[3:]):
        raise board.BoardError(f"usage: {USAGE} · /secrets allow|disallow <name> @who…")
    return action, parts[2], list(dict.fromkeys(h.lstrip("@").lower() for h in parts[3:]))


def pointed(conn, workspace_id: int, name: str, member_id: int):
    """The item a `pointman://secret/NAME` names, as `member_id` may use it: its newest ready version."""
    it = vault.item(conn, name)
    cur = vault.current(conn, name) if it is not None and it["workspace_id"] == workspace_id and \
        it["revoked_at"] is None else None
    if cur is None or not vault.may_use_item(conn, name, member_id):
        raise board.BoardError(f"there's no {name} in the vault that you may use: seal its value first (the apps' "
                               f"form, or `pointman secrets add {name}`), then send its pointer")
    return cur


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
    """A post by principal `p` that's /secrets allow or disallow does that, and is posted as a note of it; /secrets
    add with its pointer is posted as written, and share as `/secrets share NAME pointman://secret/NAME`, once NAME
    is in the vault for them. Returns the post's id, or None if the text is an ordinary post. Inside the caller's
    transaction."""
    parsed = parse(text)
    if parsed is None:
        return None
    action, name, handles = parsed
    if action in ("list", "remove"):
        raise board.BoardError(f"/secrets {action} is run, not posted: the apps' \"/\" menu runs it for you, as "
                               f"`pointman secrets {action}` does")
    if thread_id is None:
        raise board.BoardError(IN_A_THREAD)
    root = board.message(conn, thread_id)
    root_id = root["thread_id"] or root["id"]
    if action in ("add", "share"):
        cur = pointed(conn, root_workspace(conn, root), name, p.member_id)
        body = text.strip() if action == "add" else f"/secrets share {name} {POINTER}{name}"
        return board.post(conn, root["channel_id"], p.member_id, body, thread_id=root_id,
                          meta={"secret_pointer": {"name": name, "version": cur["version"]}})
    may_change(conn, name, p.member_id)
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


def root_workspace(conn, root) -> int:
    return conn.execute("SELECT workspace_id FROM channels WHERE id = ?", (root["channel_id"],)).fetchone()[0]
