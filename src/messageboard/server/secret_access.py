"""Who may use a stored secret, changed after it's stored (MB-243; James, thread 649 [3401]): an agent
couldn't use DEER_API_KEY because James had stored it for himself, and only an agent's own request card
(secret_requests.on_decided) could add someone to an item's list.

`/secrets update <name> --access-add @who` (and `--access-remove`) changes the list: the .proto's UpdateSecret
(TYPES-8; it was a posted `/secrets allow|disallow`), as `PUT` and `DELETE …/secrets/{name}/access/{handle}` do.
`allow` here is the one rule for adding someone. Only a person changes a list: whoever stored the item, or an owner or
admin of its workspace.

A value is never posted (James, thread 7431 [13773]): it's sealed where it's typed (the apps' form, `pointman secrets
add`), and `/secrets add NAME pointman://secret/NAME` is what's sent in its place, kept as the poster's post, a pointer
to it in the thread. Any other value is refused, and never repeated back. The typed verbs (`/secrets list`, `get`…)
are run, not posted (v1/commands.py).

`/secrets share NAME` in a thread posts that pointer again, as `/secrets share NAME pointman://secret/NAME`, for one
that's stored already (James, thread 649 [15747]): the apps draw it as the chip a tap reveals and copies, for whoever
may use it. As with add, only if the poster may use it, and the value is never touched. It was `/secrets get` until
the typed get took that name (TYPES-8).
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
    """'/secrets add KEY pointman://secret/KEY' -> ('add', 'KEY', []); '/secrets share KEY' (or with its pointer
    after) -> ('share', 'KEY', []); None if the post isn't /secrets. A value where the pointer goes is refused
    (NOT_A_POST), and anything else is its usage."""
    parts = (text or "").strip().split()
    if not parts or parts[0].lower() != "/secrets":
        return None
    action = parts[1].lower() if len(parts) > 1 else ""
    if action == "add":
        if len(parts) == 4 and parts[3] == POINTER + parts[2]:
            return "add", parts[2], []
        raise board.BoardError(NOT_A_POST)
    if action == "share" and (len(parts) == 3 or (len(parts) == 4 and parts[3] == POINTER + parts[2])):
        return "share", parts[2], []
    if action in ("allow", "disallow"):
        raise board.BoardError(f"/secrets {action} is `/secrets update <name> --access-"
                               f"{'add' if action == 'allow' else 'remove'} @who` now, a person's (whoever stored it, "
                               "or an owner or admin); an agent asks for a secret with ask_secret")
    raise board.BoardError(f"usage: {USAGE}")


def pointed(conn, workspace_id: int, name: str, member_id: int):
    """The item a `pointman://secret/NAME` names, as `member_id` may use it: its newest ready version."""
    it = vault.item(conn, name)
    cur = vault.current(conn, name) if it is not None and it["workspace_id"] == workspace_id and \
        it["revoked_at"] is None else None
    if cur is None or not vault.may_use_item(conn, name, member_id):
        raise board.BoardError(f"there's no {name} in the vault that you may use: seal its value first (the apps' "
                               f"form, or `pointman secrets add {name}`), then send its pointer")
    return cur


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


def run(conn, p, text: str, *, thread_id: int | None) -> int | None:
    """A post by principal `p` that's /secrets add with its pointer is posted as written, and share as `/secrets share
    NAME pointman://secret/NAME`, once NAME is in the vault for them. Returns the post's id, or None if the text is an
    ordinary post. Inside the caller's transaction."""
    parsed = parse(text)
    if parsed is None:
        return None
    action, name, _ = parsed
    if thread_id is None:
        raise board.BoardError(IN_A_THREAD)
    root = board.message(conn, thread_id)
    cur = pointed(conn, root_workspace(conn, root), name, p.member_id)
    body = text.strip() if action == "add" else f"/secrets share {name} {POINTER}{name}"
    return board.post(conn, root["channel_id"], p.member_id, body, thread_id=root["thread_id"] or root["id"],
                      meta={"secret_pointer": {"name": name, "version": cur["version"]}})


def root_workspace(conn, root) -> int:
    return conn.execute("SELECT workspace_id FROM channels WHERE id = ?", (root["channel_id"],)).fetchone()[0]
