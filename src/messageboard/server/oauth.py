"""Signing in to an integration with OAuth, from the apps or a session (PRD step 5;
docs/dev/extensions.md, "MCP servers through the node").

- **Starting:** the node's extension makes the authorization link, and PKCE's verifier stays in
  the extension. The node registers the link's `state` here: which machine, extension and person.
- **Coming back:** the provider sends the person's browser to /oauth/callback with a code (`came_back`). Core
  can't tell whose browser that is, so it holds the code under a one-time token for that browser
  (finishes.py, MB-820: login CSRF), and finishes only when the sign-in's own person redeems it in their app
  (`finish`). Then it keeps the code in memory only, for a few minutes, and queues `oauth_code` (the state, never
  the code) for that machine. The node takes the code once (`take_code`) and hands it to the extension.
  The code is never stored or logged; alone, without the verifier, it's useless anyway.
- **Tokens:** the node seals them in the vault, one item per person and extension
  (`oauth.<extension>.<handle>`), on that person's access list only, and noted as theirs. Every
  session that uses it goes through the node, so no session ever sees the token.
- **Whose:** an agent's sign-in is its person's: whoever spawned it, else the workspace's owner,
  so on a shared machine someone else's agents never use your login.
- **Every node it's on** (thread 10562 [10805]): the version the signing node seals to itself is
  resealed, by a machine holding it, to each other machine the extension is on (ext_scope.machines),
  so one sign-in works on all of them, and on one that joins later as soon as it asks.
- **One refresher:** providers rotate refresh tokens, so two nodes refreshing knock each other out.
  One machine refreshes each person's tokens (oauth_refreshers): the one that signed in last; or, once
  that one has been away 15 minutes (off the stream, no heartbeat) or the extension isn't on it any
  more, the next to ask that holds the newest version. Only it stores a new version without a
  sign-in's state (409 not_refresher); the others load what it stores.
"""

from __future__ import annotations

import hashlib
import logging
import re
import threading
from urllib.parse import urlsplit

from ..typed import jobparams
from . import audit, board, db, ext_scope, finishes, mcp_servers, names, text_refs, vault

log = logging.getLogger("messageboard.oauth")

STATE_SECONDS = 900
CODE_SECONDS = 300
CALLBACK_WAIT = 25          # FinishSignIn waits this long for the node, to say how it went
AWAY_SECONDS = 900          # a refresher away this long hands refreshing on; a sign-in's save comes this soon after
# an extension's id, or a workspace MCP server's name (mcp_servers.NAME): its node signs in to one as to an
# `[mcp]` extension of that name
EXTENSION = re.compile(r"^[a-z0-9][a-z0-9_-]{0,31}$")

# state hash -> (code, iss, expires): in memory only, so it's never written anywhere
_codes: dict[str, tuple[str, str | None, float]] = {}
# state hash -> (the provider's link, expires): what a sign-in's go link 302s to (MB-820), in memory only, as its state
_pages: dict[str, tuple[str, float]] = {}
_lock = threading.Lock()

# since when a machine's node has been off the stream (app.py sets it to Streams.off_since): None while one is on
# it, else when its last stream went, or core's start for one not seen since
_started = db.now()
off_since = lambda machine: _started  # noqa: E731


class OAuthError(Exception):
    pass


class NotRefresher(OAuthError):
    """A new version of tokens from a machine that doesn't refresh them (409 not_refresher)."""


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


def register(conn, *, state: str, extension: str, machine: str, person_id: int, started_by: int | None,
             url: str | None = None) -> None:
    """A node's extension made a sign-in link with this state: remember where it goes back to, and the link itself
    (`url`, in memory only), which people reach by core's go link (`page`, MB-820)."""
    if len(state or "") < 16:
        raise OAuthError("a state must be at least 16 characters")
    t = db.now()
    if provider_link(url):
        with _lock:
            for k, v in list(_pages.items()):
                if v[1] < t:
                    _pages.pop(k, None)
            _pages[_hash(state)] = (url, t + STATE_SECONDS)
    conn.execute("DELETE FROM oauth_states WHERE expires_at < ?", (t - 86400,))
    from .node_binding import workspace_of_machine
    conn.execute("""INSERT INTO oauth_states (state_hash, extension, machine_id, person_id, started_by, created_at,
                                             expires_at, workspace_id) VALUES (?, ?, ?, ?, ?, ?, ?, ?)
                    ON CONFLICT (state_hash) DO UPDATE SET extension = excluded.extension,
                        machine_id = excluded.machine_id, workspace_id = excluded.workspace_id,
                        person_id = excluded.person_id, started_by = excluded.started_by,
                        created_at = excluded.created_at, expires_at = excluded.expires_at, request_id = NULL,
                        used_at = NULL""",
                 (_hash(state), check_extension(extension), names.machine_number(conn, machine, make=True), person_id,
                  started_by, t, t + STATE_SECONDS, workspace_of_machine(conn, machine)))
    from . import job_cards       # the /sign-in card waiting for it follows it now (MB-1190)

    got = conn.execute("SELECT id FROM oauth_states WHERE state_hash = ?", (_hash(state),)).fetchone()
    job_cards.registered(conn, got["id"], extension, person_id)


def provider_link(url: str | None) -> bool:
    """A provider's page core's go link may send a browser to: https, or http on this machine (a provider run locally,
    as tests' is)."""
    p = urlsplit(url or "")
    return p.scheme == "https" or (p.scheme == "http" and p.hostname in ("127.0.0.1", "localhost", "::1"))


def page(conn, h: str) -> str | None:
    """The provider's page an MCP sign-in's go link (`/oauth/go/<h>`, h its state's hash) opens, while it waits: None
    once it came back or ran out of time, after a restart, or for a hash that isn't one."""
    with _lock:
        got = _pages.get(h)
    if got is None or got[1] < db.now():
        return None
    r = conn.execute("SELECT used_at, expires_at FROM oauth_states WHERE state_hash = ?", (h,)).fetchone()
    return got[0] if r is not None and r["used_at"] is None and r["expires_at"] >= db.now() else None


def waiting_for(conn, h: str, member_id: int) -> bool:
    """Whether a go link's hash is an MCP sign-in of this person's (its `person_id`: an agent's are its person's) that
    waits for its page (MB-832)."""
    r = conn.execute("SELECT person_id FROM oauth_states WHERE state_hash = ?", (h,)).fetchone()
    return r is not None and r["person_id"] == member_id and page(conn, h) is not None


def came_back(conn, state: str, code: str, iss: str | None = None) -> dict:
    """The provider sent a browser back: the state is used once, and its code is held for the sign-in's person to
    finish (finishes.py). Returns what the page says: the extension, machine, person and the token for that browser."""
    row = _row(conn, state)
    if row is None:
        raise OAuthError("this sign-in link isn't one of ours, or it was already used")
    if row["used_at"] is not None:
        raise OAuthError("this sign-in was already finished")
    if row["expires_at"] < db.now():
        raise OAuthError("This sign-in link has expired. Start it again from Pointman.")
    if not code:
        raise OAuthError("the sign-in came back without a code")
    conn.execute("UPDATE oauth_states SET used_at = ? WHERE state_hash = ?", (db.now(), row["state_hash"]))
    text_refs.touch(conn, "sign_in", str(row["id"]))       # finishing, on the posts that name it (MB-1056)
    person = board.member(conn, row["person_id"])["handle"]
    return {"extension": row["extension"], "machine": row["machine"], "person": person,
            "token": finishes.hold(finishes.MCP, state, code, iss, extension=row["extension"], label=None,
                                   person=person)}


def refused(conn, state: str, why: str) -> None:
    """The provider sent the browser back with an error (the person cancelled, say): the sign-in is over, saying why
    (MB-1056: its card says so). Nothing for a state that isn't one, or is used."""
    got = conn.execute("""UPDATE oauth_states SET used_at = ?, error = ? WHERE state_hash = ? AND used_at IS NULL
                          RETURNING id""", (db.now(), (why or "")[:300], _hash(state or ""))).fetchone()
    if got is not None:
        text_refs.touch(conn, "sign_in", str(got[0]))


def finish(conn, state: str, code: str, iss: str | None, member_id: int) -> dict:
    """The person's app redeemed the callback's token: queue the code for the machine that started the sign-in, in
    memory, if `member_id` is its person (OAuthError otherwise). Returns {extension, machine, person, request_id}."""
    row = _row(conn, state)
    if row is None or row["used_at"] is None or row["request_id"] is not None:
        raise OAuthError("This sign-in has already finished or was stopped. Start it again from Pointman.")
    person = board.member(conn, row["person_id"])
    if row["person_id"] != member_id:
        raise OAuthError(f"@{person['handle']} started this sign-in, so only they can finish it. Nothing was saved.")
    t = db.now()
    rid = conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine_id, workspace_id, created_at,
                                                updated_at) VALUES ('oauth_code', ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                       (db.dumps(jobparams.params("oauth_code", {"extension": row["extension"], "state": state,
                                                          "person": person["handle"]})),
                        person["handle"], person["id"], names.known_machine(conn, row["machine"]),
                        audit.workspace_of(conn, person["id"]), t, t)).fetchone()[0]
    conn.execute("UPDATE oauth_states SET request_id = ? WHERE state_hash = ?", (rid, row["state_hash"]))
    text_refs.touch(conn, "sign_in", str(row["id"]))
    with _lock:
        for k, v in list(_codes.items()):
            if v[2] < t:
                _codes.pop(k, None)
        _codes[row["state_hash"]] = (code, iss, t + CODE_SECONDS)
    agent = row["started_by"] if row["started_by"] not in (None, row["person_id"]) else None
    return {"extension": row["extension"], "machine": row["machine"], "person": person["handle"], "request_id": rid,
            "agent": board.member(conn, agent)["handle"] if agent else None}


def person_id(conn, state: str) -> int | None:
    """Whose sign-in a state is: its person's member id."""
    row = _row(conn, state)
    return row["person_id"] if row is not None else None


def _row(conn, state: str):
    return conn.execute("""SELECT o.*, mc.name AS machine FROM oauth_states o JOIN machines mc ON mc.id = o.machine_id
                           WHERE o.state_hash = ?""", (_hash(state or ""),)).fetchone()


def take_code(conn, state: str, machine: str) -> tuple[str, str | None]:
    """The code, once, for the machine whose sign-in it is (noted as taken: the tokens' save follows)."""
    h = _hash(state or "")
    row = conn.execute("""SELECT mc.name AS machine FROM oauth_states o JOIN machines mc ON mc.id = o.machine_id
                          WHERE o.state_hash = ?""", (h,)).fetchone()
    if row is None or row["machine"] != machine:
        raise OAuthError("no code is waiting for that sign-in on this machine")
    with _lock:
        got = _codes.pop(h, None)
    if got is None or got[2] < db.now():
        raise OAuthError("the code is gone (taken already, or core restarted): sign in again")
    conn.execute("UPDATE oauth_states SET taken_at = ? WHERE state_hash = ?", (db.now(), h))
    return got[0], got[1]


# ---------------------------------------------------------------- tokens, sealed in the vault


def parts(name: str) -> tuple[str, str] | None:
    """A vault item's extension and person's handle, if it's someone's tokens (oauth.<extension>.<handle>)."""
    kind, _, rest = (name or "").partition(".")
    extension, _, handle = rest.partition(".")
    return (extension, handle) if kind == "oauth" and EXTENSION.match(extension) and handle else None


def _signing(conn, state: str | None, extension: str, person_id: int, machine: str) -> str | None:
    """The state's hash, if this machine took its code, for this person and extension, in the last 15 minutes."""
    if not state:
        return None
    r = conn.execute("""SELECT o.*, mc.name AS machine FROM oauth_states o JOIN machines mc ON mc.id = o.machine_id
                        WHERE o.state_hash = ?""", (_hash(state),)).fetchone()
    ok = r is not None and r["machine"] == machine and r["extension"] == extension and \
        r["person_id"] == person_id and r["taken_at"] is not None and db.now() - r["taken_at"] <= AWAY_SECONDS
    return r["state_hash"] if ok else None


def new_tokens(conn, *, extension: str, person_id: int, machine: str, state: str | None = None) -> int:
    """A new version of a person's tokens, for the node to seal (then PUT /api/agent/secrets/{id}). A sign-in's
    (`state`, its code taken here) makes this machine their refresher; otherwise only the refresher stores one (the
    first to, when there's none), and any other machine is NotRefresher."""
    person = board.member(conn, person_id)
    name = item_name(check_extension(extension), person["handle"])
    signing = _signing(conn, state, extension, person_id, machine)
    had = refresher(conn, name)
    if signing is None and had not in (None, machine):
        raise NotRefresher(f"{had} refreshes @{person['handle']}'s {extension} sign-in, not {machine}: this machine "
                           f"uses what {had} stores")
    sid = vault.store(conn, name=name, member_id=person_id, machine=machine, grant=[], hours=None,
                      note=f"{extension} sign-in for @{person['handle']} (kept by the node; never shown)",
                      channel_id=None, text="")
    if had != machine:            # (after the store: a first sign-in's item has its number from it)
        _hand_to(conn, name, machine, had)
    if signing is not None:
        got = conn.execute("UPDATE oauth_states SET secret_id = ? WHERE state_hash = ? RETURNING id",
                           (sid, signing)).fetchone()
        text_refs.touch(conn, "sign_in", str(got[0]))      # done (MB-1056)
    return sid


def tokens_seal(conn, *, extension: str, person_id: int, machine: str) -> dict | None:
    """`{secret_id, sealed, refresh}`: the newest version of the person's tokens sealed to this machine (a newer one
    may be on its way here), and whether this machine refreshes them; None when none is. A machine the extension
    is on that lacks the newest has it resealed to it."""
    person = board.member(conn, person_id)
    name = item_name(check_extension(extension), person["handle"])
    it = vault.item(conn, name)
    if it is None or it["revoked_at"] is not None:
        return None
    got = conn.execute("""SELECT s.id, x.sealed FROM secrets s JOIN secret_seals x ON x.secret_id = s.id
                          WHERE s.item_id = (SELECT id FROM vault_items WHERE name = ?) AND s.status = 'ready'
                            AND x.machine_id = (SELECT id FROM machines WHERE name = ?)
                          ORDER BY s.version DESC NULLS LAST LIMIT 1""", (name, machine)).fetchone()
    cur = vault.current(conn, name)
    if cur is not None and (got is None or got["id"] != cur["id"]) and \
            machine in ext_scope.machines(conn, it["workspace_id"], extension):
        reseal(conn, name)
    if got is None:
        return None
    return {"secret_id": got["id"], "sealed": got["sealed"], "refresh": refreshes(conn, name, machine)}


def signed_in_on(conn, extension: str, person_id: int) -> list[str]:
    """The machines the person's sign-in to the extension works on: those holding a seal of any version that's
    kept (forget_old_versions), while the item isn't revoked."""
    person = board.member(conn, person_id)
    if person is None or not EXTENSION.match(extension or ""):
        return []
    name = item_name(extension, person["handle"])
    it = vault.item(conn, name)
    if it is None or it["revoked_at"] is not None:
        return []
    return [r["machine"] for r in conn.execute("""SELECT DISTINCT mc.name AS machine FROM secret_seals x
                                                  JOIN secrets s ON s.id = x.secret_id
                                                  JOIN machines mc ON mc.id = x.machine_id
                                                  WHERE s.item_id = ? AND s.status = 'ready' ORDER BY mc.name""",
                                               (it["id"],))]


def forget_old_versions(conn, extension: str, person_id: int, keep: int = 2) -> None:
    """A refresh makes a new version each time: only the newest few keep their seals."""
    name = item_name(extension, board.member(conn, person_id)["handle"])
    old = [r["id"] for r in conn.execute("SELECT id FROM secrets WHERE item_id = (SELECT id FROM vault_items "
                                         "WHERE name = ?) AND status = 'ready' ORDER BY version DESC NULLS LAST",
                                         (name,))][keep:]
    if old:
        conn.execute(f"DELETE FROM secret_seals WHERE secret_id IN ({','.join('?' * len(old))})", old)


# ---------------------------------------------------------------- sealed where the extension is


def machines_for_item(conn, name: str) -> set[str]:
    """The machines someone's tokens go to: wherever the extension is (vault.machines adds them)."""
    got, it = parts(name), vault.item(conn, name)
    return set(ext_scope.machines(conn, it["workspace_id"], got[0])) if got and it is not None else set()


def reseal(conn, name: str) -> int | None:
    """The newest version of someone's tokens, sealed by a machine that holds it for each machine the extension
    is on that has an approved key and no seal of it (a `secret_reseal` job). Returns the job."""
    got, it = parts(name), vault.item(conn, name)
    if got is None or it is None or it["revoked_at"] is not None:
        return None
    return mcp_servers.reseal(conn, it["workspace_id"], name, ext_scope.machines(conn, it["workspace_id"], got[0]))


def stored(conn, secret: dict) -> None:
    """A version of someone's tokens is in (vault.ready): resealed to every other machine the extension is on,
    and a sign-in's tells the apps (extension.updated, signed_in)."""
    got = parts(secret["item"])
    if got is None:
        return
    reseal(conn, secret["item"])
    if conn.execute("SELECT 1 FROM oauth_states WHERE secret_id = ?", (secret["id"],)).fetchone():
        ext_scope.changed(conn, vault.item(conn, secret["item"])["workspace_id"], got[0], "signed_in")


def resealed(conn, secret: dict, machines: list[str]) -> None:
    """A version of someone's tokens was resealed to these machines: if one held none before, they're signed in
    there now, and the apps are told."""
    got = parts(secret["item"])
    if got is None or not machines:
        return
    marks = ",".join("?" * len(machines))
    held = {r[0] for r in conn.execute(f"""SELECT mc.name FROM secret_seals x JOIN secrets s ON s.id = x.secret_id
                                           JOIN machines mc ON mc.id = x.machine_id
                                           WHERE s.item_id = ? AND s.id <> ? AND mc.name IN ({marks})""",
                                       (secret["item_id"], secret["id"], *machines))}
    if set(machines) - held:
        ext_scope.changed(conn, vault.item(conn, secret["item"])["workspace_id"], got[0], "signed_in")


# ---------------------------------------------------------------- who refreshes them


def refresher(conn, name: str) -> str | None:
    r = conn.execute("""SELECT mc.name AS machine FROM oauth_refreshers r JOIN machines mc ON mc.id = r.machine_id
                        WHERE r.item_id = (SELECT id FROM vault_items WHERE name = ?)""", (name,)).fetchone()
    return r["machine"] if r else None


def _hand_to(conn, name: str, machine: str, had: str | None) -> None:
    conn.execute("""INSERT INTO oauth_refreshers (item_id, machine_id, since)
                    VALUES ((SELECT id FROM vault_items WHERE name = ?), ?, ?)
                    ON CONFLICT (item_id) DO UPDATE SET machine_id = excluded.machine_id, since = excluded.since""",
                 (name, names.known_machine(conn, machine), db.now()))
    log.info("oauth: %s refreshes %s now (was %s)", machine, name, had or "nobody")


def away(conn, machine: str) -> bool:
    """Its node has been off the stream, and sent no heartbeat, for 15 minutes."""
    t, now = off_since(machine), db.now()
    if t is None or now - t < AWAY_SECONDS:
        return False
    return conn.execute(f"SELECT 1 FROM agents WHERE last_seen > ? AND {db.json_text('info', 'hostname')} = ?",
                        (now - AWAY_SECONDS, machine)).fetchone() is None


def refreshes(conn, name: str, machine: str) -> bool:
    """Whether this machine refreshes someone's tokens: it does, or takes it on now, being where the extension is
    and holding a seal of the newest version, from nobody, or from a machine that's away (15 minutes) or that the
    extension isn't on any more."""
    had = refresher(conn, name)
    if had == machine:
        return True
    got, it, cur = parts(name), vault.item(conn, name), vault.current(conn, name)
    if got is None or it is None or cur is None or vault.seal_for(conn, cur["id"], machine) is None:
        return False
    on = ext_scope.machines(conn, it["workspace_id"], got[0])
    if machine not in on or had is not None and had in on and not away(conn, had):
        return False
    _hand_to(conn, name, machine, had)
    return True


def refreshed_by(conn, workspace_id: int, machine: str) -> list[dict]:
    """`[{extension, person}]`: whose tokens this machine refreshes, taking on any it may now (refreshes)."""
    names = [r[0] for r in conn.execute(
        """SELECT i.name FROM oauth_refreshers r JOIN vault_items i ON i.id = r.item_id
           WHERE r.machine_id = (SELECT id FROM machines WHERE name = ?) AND i.workspace_id = ? AND i.revoked_at IS NULL
           UNION SELECT i.name FROM secrets s JOIN secret_seals x ON x.secret_id = s.id
           JOIN vault_items i ON i.id = s.item_id
           WHERE x.machine_id = (SELECT id FROM machines WHERE name = ?) AND i.workspace_id = ?
                 AND i.revoked_at IS NULL AND s.status = 'ready' AND i.name LIKE 'oauth.%'""",
        (machine, workspace_id, machine, workspace_id))]
    return [{"extension": got[0], "person": got[1]} for name in sorted(names)
            if (got := parts(name)) and refreshes(conn, name, machine)]
