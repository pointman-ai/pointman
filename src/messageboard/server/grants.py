"""Signing in through api.pointman.ai (thread 9927 [10443]): a short grant it signs, traded here for a device's token.

A client signed in with WorkOS asks api.pointman.ai for a grant to one workspace, then sends it to that workspace's
core (`POST /v1/auth/grant`). Core checks it against api.pointman.ai's published keys and answers with an app token
that is already a device's, as a QR pairing's from a device is (pairing.py), so there's no Let in. Cores trust only
the grants and never hold a WorkOS secret.

- **Off unless MB_GRANT_ISSUER is set** (`https://api.pointman.ai`): a self-hosted core pairs as before.
- **A grant** is an ES256 JWT with `kid` in its header, and `iss`, `aud` (this core's URL, as base_url builds it),
  `sub` (the WorkOS user), `email`, `name`, `role`, `ws` (the workspace's slug), `jti`, `iat` and `exp`, at most
  MAX_LIFE apart. Times have LEEWAY either way.
- **Keys** are `<iss>/.well-known/jwks.json`, fetched again on an unknown `kid` at most once every REFETCH seconds,
  so a new key should be published there a minute before it signs anything.
- **A grant works once:** its `jti` is kept (grant_jtis) until the grant would be refused anyway.
- **Who:** the workspace's member with that WorkOS user (identities, tool `workos`), made at their first sign-in.
  Their role is the grant's each time: api.pointman.ai keeps who's in the workspace, and as what.
- **A new role** (`POST /v1/auth/role`): api.pointman.ai signs a role change (`act` `role`, with `role`), and the
  member has it at once, on the devices they're already in on, not only from their next sign-in.
- **Shutting someone out** (`POST /v1/auth/revoke`): api.pointman.ai signs a removal with the same keys, `act`
  `remove` and no role, email or name, before it takes them out of the workspace there. Core takes that member out
  of the workspace and deletes every token of theirs (apps, nodes), so their devices stop at once. A grant is never
  a removal and a removal never a grant (`act`); each works once, from the same jtis.
- **GitHub, shared** (MB-517): api.pointman.ai signs the installations someone may connect (`act` `github`) and
  sends them back here with them (github_app.finish_shared).
"""

from __future__ import annotations

import re
import secrets
import threading
import unicodedata

import jwt

from . import audit, board, db, machines, mirrors
from .admin import hash_token
from ..env import env

LEEWAY = 30          # seconds either way on iat and exp (clocks differ)
MAX_LIFE = 120       # the longest a grant is good for (exp - iat)
REFETCH = 60         # an unknown kid fetches the keys again at most this often
ROLES = ("owner", "admin", "member")
TOOL = "workos"      # identities' tool for a WorkOS user


class GrantError(Exception):
    def __init__(self, status: int, code: str, message: str):
        super().__init__(message)
        self.status, self.code = status, code


def _invalid(message: str) -> GrantError:
    return GrantError(401, "invalid_grant", message)


def _expired(message: str) -> GrantError:
    return GrantError(401, "grant_expired", message)


def issuer() -> str | None:
    """Whose grants this core takes (MB_GRANT_ISSUER), or None: it takes none."""
    return (env("GRANT_ISSUER") or "").strip().rstrip("/") or None


_clients: dict[str, jwt.PyJWKClient] = {}
_clients_lock = threading.Lock()


def keys(iss: str) -> jwt.PyJWKClient:
    """iss's published keys, kept for a few minutes (PyJWKClient's cache)."""
    with _clients_lock:
        if iss not in _clients:
            _clients[iss] = jwt.PyJWKClient(f"{iss}/.well-known/jwks.json", timeout=5, cooldown_duration=REFETCH)
        return _clients[iss]


def _checked(token: str, iss: str, audience: str) -> dict:
    """A grant's or a removal's claims, if `iss` signed it for this core (`audience`) and it's still good. Fetches
    iss's keys when it must, so call it outside a transaction."""
    try:
        header = jwt.get_unverified_header(token)
    except jwt.InvalidTokenError:
        raise _invalid("that isn't a grant") from None
    if header.get("alg") != "ES256":
        raise _invalid("a grant is signed with ES256")
    if not isinstance(kid := header.get("kid"), str) or not kid:
        raise _invalid("a grant names its key (kid)")
    try:
        key = keys(iss).get_signing_key(kid)
    except jwt.PyJWKClientConnectionError:
        raise GrantError(503, "upstream", f"couldn't fetch {iss}'s keys: try again in a minute") from None
    except (jwt.PyJWKClientError, jwt.PyJWKSetError):
        raise _invalid(f"{iss} has no key {kid!r}") from None
    try:
        claims = jwt.decode(token, key.key, algorithms=["ES256"], issuer=iss, audience=audience, leeway=LEEWAY,
                            options={"require": ["iss", "aud", "sub", "jti", "iat", "exp"], "strict_aud": True})
    except jwt.ExpiredSignatureError:
        raise _expired("that grant has expired: ask for another") from None
    except jwt.InvalidTokenError as e:
        raise _invalid(f"that grant isn't good here: {e}") from None
    if claims["exp"] - claims["iat"] > MAX_LIFE:
        raise _invalid(f"a grant is good for at most {MAX_LIFE} s")
    if not isinstance(claims.get("ws"), str) or not claims["ws"]:
        raise _invalid("a grant names its workspace (ws)")
    if not isinstance(claims["sub"], str) or not claims["sub"] or not isinstance(claims["jti"], str) or not claims["jti"]:
        raise _invalid("a grant's sub and jti are strings")
    return claims


def verify(grant: str, iss: str, audience: str) -> dict:
    """A sign-in grant's claims (see _checked). A removal is refused here."""
    claims = _checked(grant, iss, audience)
    if "act" in claims:
        raise _invalid("that's a removal, not a sign-in grant")
    if claims.get("role") not in ROLES:
        raise _invalid("a grant's role is owner, admin or member")
    if not all(isinstance(claims.get(k) or "", str) for k in ("email", "name")):
        raise _invalid("a grant's sub, jti, email and name are strings")
    return claims


def verify_removal(token: str, iss: str, audience: str) -> dict:
    """A removal's claims (see _checked): `act` is `remove`."""
    claims = _checked(token, iss, audience)
    if claims.get("act") != "remove":
        raise _invalid("that isn't a removal (act remove)")
    return claims


def verify_role(token: str, iss: str, audience: str) -> dict:
    """A role change's claims (see _checked): `act` is `role`, and `role` is owner, admin or member."""
    claims = _checked(token, iss, audience)
    if claims.get("act") != "role":
        raise _invalid("that isn't a role change (act role)")
    if claims.get("role") not in ROLES:
        raise _invalid("a role change's role is owner, admin or member")
    return claims


def verify_github(token: str, iss: str, audience: str) -> dict:
    """GitHub installations api.pointman.ai checked for someone connecting them here, with the shared App (MB-517;
    github_app.finish_shared; see _checked): `act` is `github`, `sub` their GitHub user's id, and `installations`
    each one's id, account, account_type, repos and suspended. Works once, as a grant does."""
    claims = _checked(token, iss, audience)
    if claims.get("act") != "github":
        raise _invalid("that isn't a GitHub connection (act github)")
    found = claims.get("installations")
    if not isinstance(found, list) or not found or not all(
            isinstance(i, dict) and isinstance(i.get("id"), int) and isinstance(i.get("account"), str) for i in found):
        raise _invalid("a GitHub connection lists its installations, each with its id and account")
    return claims


def _once(conn, claims: dict) -> None:
    """Keep the grant's jti, or refuse it when it's been used."""
    conn.execute("DELETE FROM grant_jtis WHERE expires_at < ?", (db.now(),))
    if conn.execute("INSERT INTO grant_jtis (jti, expires_at) VALUES (?, ?) ON CONFLICT DO NOTHING RETURNING jti",
                    (claims["jti"], claims["exp"] + LEEWAY)).fetchone() is None:
        raise _expired("that grant has been used: ask for another")


def _workspace(conn, slug: str) -> int:
    ws = conn.execute("SELECT id FROM workspaces WHERE slug = ?", (slug,)).fetchone()
    if ws is None:
        raise GrantError(404, "not_found", "no such workspace")
    return ws["id"]


def sign_in(conn, claims: dict, device: str | None, kind: str) -> tuple[str, int, int]:
    """Trade a checked grant's claims for a device's app token, once: (token, member_id, workspace_id). Inside a
    transaction, so a grant refused here (no such workspace) can still be used."""
    t = db.now()
    _once(conn, claims)
    ws_id = _workspace(conn, claims["ws"])
    email = claims.get("email") or ""
    member_id = mirrors.member_for(conn, ws_id, TOOL, claims["sub"])
    if member_id is None:
        member_id = new_person(conn, claims.get("name") or "", email)
        mirrors.set_identity(conn, ws_id, TOOL, claims["sub"], member_id, email or None)
    conn.execute("""INSERT INTO workspace_members (workspace_id, member_id, role, joined_at) VALUES (?, ?, ?, ?)
                    ON CONFLICT (workspace_id, member_id) DO UPDATE SET role = excluded.role""",
                 (ws_id, member_id, claims["role"], t))
    label = (device or "").strip()[:64] or "a new device"
    token = f"mb_{secrets.token_urlsafe(24)}"
    tid = conn.execute("INSERT INTO tokens (name, role, token_hash, member_id, created_at, paired_at) "
                       "VALUES (?, 'member', ?, ?, ?, ?) RETURNING id",
                       (label, hash_token(token), member_id, t, t)).fetchone()[0]
    audit.record(conn, member_id, "auth.grant", f"app_{tid}",
                 {"name": label, "kind": kind, "role": claims["role"], "sub": claims["sub"]},
                 token_id=tid, token_kind="app", workspace_id=ws_id)
    return token, member_id, ws_id


def remove(conn, claims: dict) -> tuple[int | None, list[int]]:
    """Take a checked removal's WorkOS user out of its workspace, once: (member_id, the ids of their tokens now
    deleted), or (None, []) for someone who never signed in here. Their identity stays, so a person invited back
    is the same member again. Inside a transaction."""
    _once(conn, claims)
    ws_id = _workspace(conn, claims["ws"])
    member_id = mirrors.member_for(conn, ws_id, TOOL, claims["sub"])
    if member_id is None:
        return None, []
    left = conn.execute("DELETE FROM workspace_members WHERE workspace_id = ? AND member_id = ? RETURNING role",
                        (ws_id, member_id)).fetchone()
    ids = [r[0] for r in conn.execute("SELECT id FROM tokens WHERE member_id = ? ORDER BY id", (member_id,))]
    if ids:
        marks = ",".join("?" * len(ids))
        conn.execute(f"DELETE FROM node_machines WHERE token_id IN ({marks})", ids)     # admin.revoke_token's order
        conn.execute(f"DELETE FROM tokens WHERE id IN ({marks})", ids)
    # and the machines they added from their devices (machines.py), whose tokens are their nodes' own
    gone = [m for m in machines.of(conn, member_id) if m["workspace_id"] == ws_id]
    ids += [machines.remove(conn, member_id, m["machine"])["token_id"] for m in gone]
    audit.record(conn, member_id, "auth.remove", f"@{board.member(conn, member_id)['handle']}",
                 {"by": claims["iss"], "sub": claims["sub"], "role": left["role"] if left else None, "tokens": len(ids),
                  **({"machines": [m["machine"] for m in gone]} if gone else {})},
                 workspace_id=ws_id)
    return member_id, ids


def set_role(conn, claims: dict) -> tuple[int | None, str | None]:
    """Give a checked role change's WorkOS user their new role in its workspace at once, on devices already in
    as well as at their next sign-in (platformer's threat model, thread 9793: a demoted admin stayed admin): (member_id,
    the role they had), or (None, None) for someone who never signed in here or has left. Inside a transaction."""
    _once(conn, claims)
    ws_id = _workspace(conn, claims["ws"])
    member_id = mirrors.member_for(conn, ws_id, TOOL, claims["sub"])
    if member_id is None:
        return None, None
    had = conn.execute("SELECT role FROM workspace_members WHERE workspace_id = ? AND member_id = ?",
                       (ws_id, member_id)).fetchone()
    if had is None:
        return None, None
    conn.execute("UPDATE workspace_members SET role = ? WHERE workspace_id = ? AND member_id = ?",
                 (claims["role"], ws_id, member_id))
    audit.record(conn, member_id, "auth.role", f"@{board.member(conn, member_id)['handle']}",
                 {"by": claims["iss"], "sub": claims["sub"], "from": had["role"], "to": claims["role"]},
                 workspace_id=ws_id)
    return member_id, had["role"]


def new_person(conn, name: str, email: str) -> int:
    """A person member for someone's first sign-in. Their handle is their name, else their email's local part,
    lowercased and cleaned, with digits added when it's taken (handles are unique across the core)."""
    local = email.partition("@")[0]
    base = _handle(name) or _handle(local) or "member"
    handle, n = base, 1
    while conn.execute("SELECT 1 FROM members WHERE handle = ?", (handle,)).fetchone():
        n += 1
        handle = base[:board.HANDLE_MAX - len(str(n))].rstrip("-") + str(n)
    display = name.strip()[:board.NAME_MAX] or local[:board.NAME_MAX] or handle
    return conn.execute("INSERT INTO members (handle, name, kind, created_at) VALUES (?, ?, 'human', ?) RETURNING id",
                        (handle, display, db.now())).fetchone()[0]


def _handle(text: str) -> str:
    """`José Núñez` -> `jose-nunez`: a handle's letters (board.rename's rule), or "" if none are left."""
    plain = unicodedata.normalize("NFKD", text).encode("ascii", "ignore").decode().lower()
    return re.sub(r"[^a-z0-9]+", "-", plain).strip("-")[:board.HANDLE_MAX].strip("-")
