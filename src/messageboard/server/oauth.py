"""Signing in to an integration with OAuth, from the apps or a session (PRD step 5;
docs/dev/extensions.md, "MCP servers through the node").

- **Starting:** the node's extension makes the authorization link, and PKCE's verifier stays in
  the extension. The node registers the link's `state` here: which machine, extension and person.
- **Coming back:** the provider sends the person's browser to /oauth/callback with a code. Core
  keeps the code in memory only, for a few minutes, and queues `oauth_code` (the state, never the
  code) for that machine. The node takes the code once (`take_code`) and hands it to the extension.
  The code is never stored or logged; alone, without the verifier, it's useless anyway.
- **Tokens:** the node seals them in the vault, one item per person and extension
  (`oauth.<extension>.<handle>`), on that person's access list only, and noted as theirs. Every
  session that uses it goes through the node, so no session ever sees the token.
- **Whose:** an agent's sign-in is its person's: whoever spawned it, else the workspace's owner,
  so on a shared machine someone else's agents never use your login.
"""

from __future__ import annotations

import hashlib
import re
import threading

from . import board, db, vault

STATE_SECONDS = 900
CODE_SECONDS = 300
CALLBACK_WAIT = 25          # the callback page waits this long to say how it went
# an extension's id, or a workspace MCP server's name (mcp_servers.NAME): its node signs in to one as to an
# `[mcp]` extension of that name
EXTENSION = re.compile(r"^[a-z0-9][a-z0-9_-]{0,31}$")

# state hash -> (code, iss, expires): in memory only, so it's never written anywhere
_codes: dict[str, tuple[str, str | None, float]] = {}
_lock = threading.Lock()


class OAuthError(Exception):
    pass


def _hash(state: str) -> str:
    return hashlib.sha256(state.encode()).hexdigest()


def person_of(conn, member_id: int) -> int:
    """The person a member acts for: a person themselves; an agent, whoever spawned it (or its
    session's agent's), else the workspace's owner."""
    seen = set()
    m = board.member(conn, member_id)
    while m is not None and m["kind"] != "human" and m["id"] not in seen:
        seen.add(m["id"])
        nxt = m["spawned_by"] or m["parent_id"]
        if not nxt:
            break
        m = board.member(conn, nxt)
    if m is not None and m["kind"] == "human":
        return m["id"]
    return db.owner_member(conn)


def item_name(extension: str, handle: str) -> str:
    return f"oauth.{extension}.{handle}"


def check_extension(extension: str) -> str:
    if not EXTENSION.match(extension or ""):
        raise OAuthError(f"{extension!r} isn't an extension's id or an MCP server's name")
    return extension


# ---------------------------------------------------------------- the flow


def register(conn, *, state: str, extension: str, machine: str, person_id: int, started_by: int | None) -> None:
    """A node's extension made a sign-in link with this state: remember where it goes back to."""
    if len(state or "") < 16:
        raise OAuthError("a state must be at least 16 characters")
    t = db.now()
    conn.execute("DELETE FROM oauth_states WHERE expires_at < ?", (t - 86400,))
    conn.execute("""INSERT INTO oauth_states (state_hash, extension, machine, person_id, started_by, created_at,
                                             expires_at) VALUES (?, ?, ?, ?, ?, ?, ?)
                    ON CONFLICT (state_hash) DO UPDATE SET extension = excluded.extension, machine = excluded.machine,
                        person_id = excluded.person_id, started_by = excluded.started_by,
                        created_at = excluded.created_at, expires_at = excluded.expires_at, request_id = NULL,
                        used_at = NULL""",
                 (_hash(state), check_extension(extension), machine, person_id, started_by, t, t + STATE_SECONDS))


def callback(conn, state: str, code: str, iss: str | None = None) -> dict:
    """The provider sent the person back: queue the code for the machine that started it, in
    memory. Returns what the page says (the extension, machine, person and the request to watch)."""
    row = conn.execute("SELECT * FROM oauth_states WHERE state_hash = ?", (_hash(state or ""),)).fetchone()
    if row is None:
        raise OAuthError("this sign-in link isn't one of ours, or it was already used")
    if row["used_at"] is not None:
        raise OAuthError("this sign-in was already finished")
    if row["expires_at"] < db.now():
        raise OAuthError("this sign-in link expired: start again")
    if not code:
        raise OAuthError("the sign-in came back without a code")
    t = db.now()
    person = board.member(conn, row["person_id"])
    rid = conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine, created_at, updated_at)
                          VALUES ('oauth_code', ?, ?, ?, ?, ?, ?) RETURNING id""",
                       (db.dumps({"extension": row["extension"], "state": state, "person": person["handle"]}),
                        person["handle"], person["id"], row["machine"], t, t)).fetchone()[0]
    conn.execute("UPDATE oauth_states SET used_at = ?, request_id = ? WHERE state_hash = ?", (t, rid, row["state_hash"]))
    with _lock:
        for k, v in list(_codes.items()):
            if v[2] < t:
                _codes.pop(k, None)
        _codes[row["state_hash"]] = (code, iss, t + CODE_SECONDS)
    return {"extension": row["extension"], "machine": row["machine"], "person": person["handle"], "request_id": rid}


def take_code(conn, state: str, machine: str) -> tuple[str, str | None]:
    """The code, once, for the machine whose sign-in it is."""
    h = _hash(state or "")
    row = conn.execute("SELECT machine FROM oauth_states WHERE state_hash = ?", (h,)).fetchone()
    if row is None or row["machine"] != machine:
        raise OAuthError("no code is waiting for that sign-in on this machine")
    with _lock:
        got = _codes.pop(h, None)
    if got is None or got[2] < db.now():
        raise OAuthError("the code is gone (taken already, or core restarted): sign in again")
    return got[0], got[1]


# ---------------------------------------------------------------- tokens, sealed in the vault


def new_tokens(conn, *, extension: str, person_id: int, machine: str) -> int:
    """A new version of a person's tokens, for the node to seal (then PUT /api/agent/secrets/{id})."""
    person = board.member(conn, person_id)
    name = item_name(check_extension(extension), person["handle"])
    return vault.store(conn, name=name, member_id=person_id, machine=machine, grant=[], hours=None,
                       note=f"{extension} sign-in for @{person['handle']} (kept by the node; never shown)",
                       channel_id=None, thread_id=None, title=None, text="")


def tokens_seal(conn, *, extension: str, person_id: int, machine: str) -> tuple[int, str] | None:
    """This machine's seal of the person's newest tokens, if they've signed in."""
    person = board.member(conn, person_id)
    name = item_name(check_extension(extension), person["handle"])
    it = vault.item(conn, name)
    if it is None or it["revoked_at"] is not None:
        return None
    cur = vault.current(conn, name)
    sealed = vault.seal_for(conn, cur["id"], machine) if cur is not None else None
    if sealed is None:
        return None
    return cur["id"], sealed


def signed_in_on(conn, extension: str, person_id: int) -> list[str]:
    """The machines the person's sign-in to the extension works on: those its newest tokens are sealed
    to (only the machine that signed in seals them), while the item isn't revoked."""
    person = board.member(conn, person_id)
    if person is None or not EXTENSION.match(extension or ""):
        return []
    name = item_name(extension, person["handle"])
    it = vault.item(conn, name)
    cur = vault.current(conn, name) if it is not None and it["revoked_at"] is None else None
    if cur is None:
        return []
    return [r["machine"] for r in conn.execute("SELECT machine FROM secret_seals WHERE secret_id = ? ORDER BY machine",
                                               (cur["id"],))]


def forget_old_versions(conn, extension: str, person_id: int, keep: int = 2) -> None:
    """A refresh makes a new version each time: only the newest few keep their seals."""
    name = item_name(extension, board.member(conn, person_id)["handle"])
    old = [r["id"] for r in conn.execute("SELECT id FROM secrets WHERE item = ? AND status = 'ready' "
                                         "ORDER BY version DESC NULLS LAST", (name,))][keep:]
    if old:
        conn.execute(f"DELETE FROM secret_seals WHERE secret_id IN ({','.join('?' * len(old))})", old)
