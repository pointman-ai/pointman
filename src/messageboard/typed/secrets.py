"""secrets_service.proto's SecretService, SecretVersionService and SignInService in core (TYPES-5): each call is
today's /v1 route underneath (v1/secrets.py), answered as the .proto's messages. Never a value: names, holders,
machines and sealed copies only, as /v1 has them. /v1's handles become MemberIds; who may use an item changes by
adding and taking away, each one /v1's own route. An agent's own (RevokeSecret not in an app, AskSecret: TYPES-7)
make /v1's and secret_requests' checks, through the same functions."""

from __future__ import annotations

import re
import time

import anyio

from pointman.v1 import common_pb2, ids_pb2, secrets_pb2, secrets_service_pb2

from ..server import board, db, secret_requests, vault
from ..server.v1 import secrets as v1_sec
from ..server.v1.common import ApiError, decode, encode, not_found
from ..server.v1.models import ExtensionSignInCode, NewSecret, Seal, Seals, SecretReveal
from . import jobparams
from .permissions import signed
from .routes import Call
from .v1bits import link, checked, handle_of, members, paged_in_order, stamp, value

Secret, SecretVersion, SignIn = secrets_pb2.Secret, secrets_pb2.SecretVersion, secrets_pb2.SignIn


def secrets_pb(c, items) -> tuple[list[secrets_pb2.Secret], common_pb2.Linked]:
    """/v1's SecretOuts as Secrets, with every member they name, once."""
    ids, summaries = members(c, [h for q in items for h in [q.created_by, *q.access, *(v.stored_by for v in q.versions),
                                                           *(e.by for e in q.log)]])
    out = []
    for q in items:
        s = Secret(name=q.name, kind=value(Secret.Kind, q.kind), keys=q.keys or [], created_at=stamp(q.created_at),
                   expired=q.expired, access=[ids[h] for h in q.access if h in ids],
                   machines=[ids_pb2.MachineId(value=m) for m in q.machines])
        for name in ("note", "version"):
            if getattr(q, name) is not None:
                setattr(s, name, getattr(q, name))
        if q.created_by in ids:
            s.created_by.CopyFrom(ids[q.created_by])
        if q.expires_at:
            s.expires_at.CopyFrom(stamp(q.expires_at))
        for v in q.versions:
            s.versions.append(version_pb(q.name, v, ids))
        for e in q.log:
            use = Secret.Use(action=value(Secret.Use.Action, e.action, "ACTION_"), at=stamp(e.at))
            for name in ("version", "detail"):
                if getattr(e, name) is not None:
                    setattr(use, name, getattr(e, name))
            if e.machine is not None:
                use.machine.value = e.machine
            if e.by in ids:
                use.by.CopyFrom(ids[e.by])
            s.log.append(use)
        out.append(s)
    return out, common_pb2.Linked(members=summaries)


def version_pb(item: str, v, ids) -> secrets_pb2.SecretVersion:
    out = SecretVersion(secret=item, version=v.version, status=value(SecretVersion.Status, v.status, "STATUS_"),
                        at=stamp(v.at))
    if v.machine is not None:
        out.machine.value = v.machine
    if v.expires_at:
        out.expires_at.CopyFrom(stamp(v.expires_at))
    if v.stored_by in ids:
        out.stored_by.CopyFrom(ids[v.stored_by])
    return out


def one(c, q):
    (s,), linked = secrets_pb(c, [q])
    return s, linked


def handle(c, ref) -> str:
    """A MemberRef as /v1's handle, a member that's there."""
    h = handle_of(c, ref)
    if h is None:
        raise not_found("member")
    return h


def sign_in_pb(q) -> secrets_pb2.SignIn:
    out = SignIn(state=value(SignIn.State, q.state, "STATE_"), waits=q.waits)
    if q.id:
        out.id.value = q.id
    if q.job:
        out.job.value = q.job
    for name, field in (("url", "url"), ("prompt", "prompt"), ("code", "code"), ("item", "secret"),
                        ("version", "version"), ("error", "error")):
        if getattr(q, name) is not None:
            setattr(out, field, getattr(q, name))
    return out


def ListSecrets(req: secrets_service_pb2.ListSecretsRequest, x: Call):
    some, more = paged_in_order(v1_sec.list_secrets(w=x.w, p=x.p, c=x.c), lambda q: q.name, req.page, 200, 200)
    secrets, linked = secrets_pb(x.c, some)
    out = secrets_service_pb2.ListSecretsResponse(secrets=secrets, linked=linked)
    if more:
        out.page.next = more
    return link(x, out)


def GetSecret(req: secrets_service_pb2.GetSecretRequest, x: Call):
    s, linked = one(x.c, v1_sec.get_secret(req.secret, req.log_limit if req.HasField("log_limit") else 200,
                                           w=x.w, p=x.p, c=x.c))
    return link(x, secrets_service_pb2.GetSecretResponse(secret=s, linked=linked))


def UpdateSecret(req: secrets_service_pb2.UpdateSecretRequest, x: Call):
    v1_sec.may_manage(x.c, x.w, x.p, v1_sec.item_row(x.c, x.w, x.p, req.secret))
    for ref in req.access_add:
        v1_sec.give_access(req.secret, handle(x.c, ref), w=x.w, p=x.p, c=x.c)
    for ref in req.access_remove:
        v1_sec.remove_access(req.secret, handle(x.c, ref), w=x.w, p=x.p, c=x.c)
    s, linked = one(x.c, v1_sec.get_secret(req.secret, 200, w=x.w, p=x.p, c=x.c))
    return link(x, secrets_service_pb2.UpdateSecretResponse(secret=s, linked=linked))


def RevokeSecret(req: secrets_service_pb2.RevokeSecretRequest, x: Call):
    """A person in an app revokes as /v1 does (whoever stored it, or owners and admins); anyone else as revoke_secret
    does: the whole item only whoever stored it first. One member's access is revoke_secret's for everyone."""
    if req.HasField("member"):
        return take_away(req, x)
    if x.p.token_kind == "app":
        return secrets_service_pb2.RevokeSecretResponse(saved=v1_sec.revoke_secret(req.secret, w=x.w, p=x.p, c=x.c))
    row = v1_sec.item_row(x.c, x.w, x.p, req.secret)
    if row["created_by"] != x.p.member_id:
        raise ApiError(403, "forbidden", f"only @{board.member(x.c, row['created_by'])['handle']} (who stored it) or a "
                                         "person in the app can revoke all of it: give `member` to take away one "
                                         "member's access")
    with db.transaction(x.c):
        saved = vault.revoke(x.c, req.secret, x.p.member_id, "@" + x.p.handle)
    return secrets_service_pb2.RevokeSecretResponse(saved=saved)


def take_away(req: secrets_service_pb2.RevokeSecretRequest, x: Call):
    """revoke_secret with a handle: anyone with access takes a member's away, and anyone gives up their own."""
    v1_sec.item_row(x.c, x.w, x.p, req.secret)
    m = board.member_by_handle(x.c, handle(x.c, req.member))
    if m is None:
        raise not_found("member")
    if m["id"] != x.p.member_id and not vault.may_use_item(x.c, req.secret, x.p.member_id):
        raise ApiError(403, "forbidden", f"only someone with access to {req.secret} can change who has it")
    try:
        with db.transaction(x.c):
            vault.take_away(x.c, req.secret, m["id"], x.p.member_id, "@" + x.p.handle)
    except board.BoardError as e:
        raise ApiError(400, "invalid_request", str(e)) from None
    return secrets_service_pb2.RevokeSecretResponse()


async def RevealSecret(req: secrets_service_pb2.RevealSecretRequest, x: Call):
    got = await v1_sec.reveal_secret(req.secret, SecretReveal(signed=signed(req.signed)), x.request, w=x.w, p=x.p)
    return secrets_service_pb2.RevealSecretResponse(sealed=got.sealed, machine=ids_pb2.MachineId(value=got.machine))


def AskSecret(req: secrets_service_pb2.AskSecretRequest, x: Call):
    """secret_requests.request posts the ask in the thread, a card for the owners (or, when it's in
    the vault already, a decision for whoever stored it)."""
    try:
        with db.transaction(x.c):
            mid = secret_requests.request(x.c, x.p.member_id, req.secret, req.why, decode("thread", req.thread.value))
            board.in_thread(x.c, x.p.member_id, mid, "posting")
            stored = "secret_access" in (db.loads(board.message(x.c, mid)["meta"], {}) or {})
    except board.BoardError as e:
        raise ApiError(400, "invalid_request", str(e)) from None
    return secrets_service_pb2.AskSecretResponse(post=ids_pb2.PostId(value=encode("post", mid)), stored=stored)


def CreateSecretVersion(req: secrets_service_pb2.CreateSecretVersionRequest, x: Call):
    body = checked(NewSecret, name=req.secret, access=[handle(x.c, ref) for ref in req.access],
                   expires_hours=req.expires_in.ToTimedelta().total_seconds() / 3600 if req.HasField("expires_in")
                   else None, note=req.note, request=req.request.value if req.HasField("request") else None,
                   thread=req.thread.value if req.HasField("thread") else None)
    made = v1_sec.make_secret(body, w=x.w, p=x.p, c=x.c)
    version = SecretVersion(id=ids_pb2.SecretId(value=made.id), secret=made.item,
                            status=SecretVersion.STATUS_READING)
    if made.version is not None:
        version.version = made.version
    return secrets_service_pb2.CreateSecretVersionResponse(
        secret_version=version, seal_to=[secrets_pb2.SealTarget(machine=ids_pb2.MachineId(value=t.machine), key=t.key)
                                          for t in made.seal_to])


def SealSecretVersion(req: secrets_service_pb2.SealSecretVersionRequest, x: Call):
    s = vault.get(x.c, decode("secret", req.secret_version.value))
    if s is not None and s["item"] != req.secret:   # the version of another item: as one that isn't there
        raise not_found("secret")
    body = checked(Seals, seals=[Seal(machine=x_.machine.value, sealed=x_.sealed) for x_ in req.seals])
    secret, linked = one(x.c, v1_sec.store_seals(req.secret_version.value, body, w=x.w, p=x.p, c=x.c))
    return link(x, secrets_service_pb2.SealSecretVersionResponse(secret=secret, linked=linked))


def GetSignIn(req: secrets_service_pb2.GetSignInRequest, x: Call):
    return secrets_service_pb2.GetSignInResponse(sign_in=sign_in_pb(
        v1_sec.get_sign_in(req.sign_in.value, w=x.w, p=x.p, c=x.c)))


def AnswerSignIn(req: secrets_service_pb2.AnswerSignInRequest, x: Call):
    q = v1_sec.sign_in_code(req.sign_in.value, checked(ExtensionSignInCode, code=req.code), w=x.w, p=x.p, c=x.c)
    return secrets_service_pb2.AnswerSignInResponse(sign_in=sign_in_pb(q))


# ---------------------------------------------------------------- on the caller's own machine (TYPES-14)
# The secrets MCP tools' work (share_secret, store_secret, save_secret, use_secret), moved here from
# server/mcp_tools.py as it was: its tools call these until ShareSecret, StoreSecret, SaveSecret and UseSecret are
# typed (options.proto `from_machine`), whose implementations they then are. The caller's machine and folder are
# x.machine()'s, never the request's.

MAX_WAIT = 120   # seconds a call waits at most for a machine to read, seal or save


def queue_on(c, machine: str, kind: str, params: dict, p) -> int:
    """A job for one machine's node, as the caller."""
    t = db.now()
    return c.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine, created_at,
                                              updated_at) VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                     (kind, db.dumps(jobparams.params(kind, params)), p.handle, p.member_id, machine, t, t)).fetchone()[0]


async def finished(x: Call, rid: int, wait: float):
    """The job once its machine has finished it, or as it stands after `wait` seconds."""
    deadline = time.monotonic() + max(0, min(wait, MAX_WAIT))
    changes = getattr(x.ctx, "changes", None)
    while True:
        seen = changes.jobs if changes else None
        r = x.c.execute("SELECT * FROM requests WHERE id = ?", (rid,)).fetchone()
        left = deadline - time.monotonic()
        if r["status"] in ("done", "failed") or left <= 0 or (changes and changes.closing):
            return r
        if changes:
            await changes.until(lambda: changes.jobs > seen, min(left, 5))   # the job list alone (pg.JOBS)
        else:
            await anyio.sleep(min(left, 1))


def owner_ref(c) -> str:
    return "@" + board.member(c, db.owner_member(c))["handle"]


def variable_names(keys) -> list[str]:
    names = [k.strip() for k in keys or [] if k.strip()]
    if bad := [k for k in names if not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", k)]:
        raise ApiError(422, "invalid_request", f"keys are variable names, like OPENAI_API_KEY (not {bad[0]!r}).")
    return names


def where(c, p, thread_id: int | None, channel_id: int | None, title: str | None):
    """The channel a share is posted in: the thread's, or a channel with a title for a new thread, if the caller may
    read and post there."""
    if thread_id is not None:
        ch = board.channel(c, board.message(c, thread_id)["channel_id"])
    elif channel_id is not None:
        ch = board.channel(c, channel_id)
        if not (title or "").strip():
            raise ApiError(422, "invalid_request", "A new thread needs a short title (or pass thread_id to post in one).")
    else:
        raise ApiError(422, "invalid_request", "Say where: thread_id=<id>, or channel='#…' and a title for a new thread.")
    if not board.can_see(c, ch, p.member_id):
        raise ApiError(403, "forbidden", board.unseen(ch))
    return ch


def unsealed(c, s) -> list[str]:
    """The machines a secret is for that aren't approved for secrets yet, so it isn't sealed for them."""
    return [m for m in vault.machines(c, s) if m not in vault.machine_keys(c, [m])]


async def share(x: Call, *, path: str, to: list[int], thread_id: int | None = None, channel_id: int | None = None,
                title: str | None = None, text: str = "", keys=None, expires_hours: float | None = None,
                wait: float = 30) -> dict:
    """share_secret: a one-off share the caller's machine reads from `path` and seals for `to`'s machines, announced
    in the thread. {secret, job, done} and, once done, {name, post, thread, recipients, unsealed}."""
    machine, cwd = x.machine()
    ch = where(x.c, x.p, thread_id, channel_id, title)
    if not to:
        raise ApiError(422, "invalid_request", "Say who may save it: to=['@handle'].")
    names = variable_names(keys)
    with db.transaction(x.c):
        vault.forget_expired(x.c)
        sid = vault.create(x.c, shared_by=x.p.member_id, machine=machine, recipients=list(dict.fromkeys(to)),
                           channel_id=ch["id"], thread_id=thread_id,
                           title=title.strip() if thread_id is None else None, text=text, hours=expires_hours)
        rid = queue_on(x.c, machine, "secret_read", {
            "secret_id": sid, "path": path, "cwd": cwd, "keys": names,
            "machines": vault.machines(x.c, vault.get(x.c, sid))}, x.p)
    r = await finished(x, rid, wait)
    if r["status"] == "failed":
        raise ApiError(422, "failed", f"The Mac couldn't share it: {r['message']}")
    out = {"secret": sid, "job": rid, "done": r["status"] == "done", "channel": ch["id"]}
    if out["done"]:
        s = vault.get(x.c, sid)
        out |= {"name": s["name"], "post": s["message_id"], "thread": s["thread_id"],
                "recipients": vault.recipients(s), "unsealed": unsealed(x.c, s)}
    return out


def find(c, ref: int | str, p):
    """A one-off share by its number, or a vault item's current version by name, if this member may use it now."""
    ref = ref.strip().lstrip("#") if isinstance(ref, str) else ref
    if isinstance(ref, int) or ref.isdigit():
        s = vault.get(c, int(ref))
        label = f"secret {ref}"
    else:
        s = vault.current(c, ref)
        label = ref
        it = vault.item(c, ref)
        if it is None:
            raise ApiError(404, "not_found", f"There's no {ref} in the vault (list_secrets shows what you can use).")
        if it["revoked_at"] is not None:
            raise ApiError(409, "conflict", f"{ref} was revoked ({it['revoked_by']}): ask for it to be stored again.")
    if s is None or s["status"] != "ready":
        raise ApiError(404, "not_found", f"There's no {label} ready to use.")
    if not vault.may_use(c, s, p.member_id):
        if s["item"]:
            raise ApiError(403, "forbidden", f"{label} isn't shared with you (@{p.handle}): ask someone with access to "
                                             f"add you (store_secret(\"{label}\", access=[\"@{p.handle}\"])).")
        raise ApiError(403, "forbidden", f"Secret {s['id']} wasn't shared with you (@{p.handle}): ask whoever shared it.")
    if vault.expired(s):
        raise ApiError(409, "conflict", f"{label} has expired: ask for it again.")
    return s


async def sealed_here(x: Call, s, machine: str, wait: float) -> None:
    """Make sure there's a seal for this machine: if there isn't, one that holds the secret (and is online) seals it
    for this one. Nothing is opened on the board."""
    if vault.seal_for(x.c, s["id"], machine) is not None:
        return
    if machine not in vault.machine_keys(x.c, [machine]):
        raise ApiError(409, "conflict", f"{machine} isn't approved for secrets yet: {owner_ref(x.c)} approves it in the "
                                        "app (Settings → Machines).")
    source = vault.reseal_source(x.c, s["id"])
    if source is None:
        held = ", ".join(vault.holders(x.c, s["id"])) or "no machine"
        raise ApiError(409, "conflict", f"It isn't sealed for {machine} yet, and the machines that hold it ({held}) "
                                        "aren't online to seal it for you. Try again when one is.")
    with db.transaction(x.c):
        rid = queue_on(x.c, source, "secret_reseal", {"secret_id": s["id"], "machines": [machine]}, x.p)
    r = await finished(x, rid, wait)
    if r["status"] == "failed":
        raise ApiError(422, "failed", f"{source} couldn't seal it for {machine}: {r['message']}")
    if r["status"] != "done":
        raise ApiError(409, "conflict", f"{source} is still sealing it for {machine} (request {rid}); try again in a "
                                        "minute.")


async def save(x: Call, *, secret: int | str, path: str, overwrite: bool = False, wait: float = 30) -> dict:
    """save_secret: the caller's machine opens its seal and writes the file. {job, done, machine} and, once done,
    {said, version}."""
    machine, cwd = x.machine()
    s = find(x.c, secret, x.p)
    await sealed_here(x, s, machine, wait)
    with db.transaction(x.c):
        rid = queue_on(x.c, machine, "secret_save",
                       {"secret_id": s["id"], "path": path, "cwd": cwd, "overwrite": overwrite}, x.p)
    r = await finished(x, rid, wait)
    if r["status"] == "failed":
        raise ApiError(422, "failed", f"Your machine couldn't save it: {r['message']}")
    return {"job": rid, "done": r["status"] == "done", "machine": machine, "said": r["message"],
            "version": s["version"] if s["item"] else None}


def give(c, name: str, people: list[int], p) -> dict:
    """store_secret with no path: `people` may use an item the caller may use. {added, access}."""
    it = vault.item(c, name)
    if it is None or it["revoked_at"] is not None:
        raise ApiError(404, "not_found", f"There's no {name} in the vault: store it with a path first.")
    if not vault.may_use_item(c, name, p.member_id):
        raise ApiError(403, "forbidden", f"Only someone with access to {name} can give it to others.")
    if not people:
        raise ApiError(422, "invalid_request", "Say who to give it to: access=['@handle'] (or a path, to store a new "
                                               "version).")
    with db.transaction(c):
        added = [m for m in people if vault.give(c, name, m, p.member_id)]
    return {"added": added, "access": vault.access(c, name)}


async def store(x: Call, *, name: str, path: str, keys=None, access: list[int] = (), expires_hours: float | None = None,
                note: str = "", thread_id: int | None = None, wait: float = 30) -> dict:
    """store_secret with a path: a new version of a vault item, read and sealed by the caller's machine. {secret,
    item, version, job, done} and, once done, {access, unsealed, before: (version, where it was saved) or None}."""
    machine, cwd = x.machine()
    names = variable_names(keys)
    ch = where(x.c, x.p, thread_id, None, None) if thread_id is not None else None
    before = vault.current(x.c, name)
    old_paths = vault.saved_at(x.c, secret_id=before["id"]) if before else []
    with db.transaction(x.c):
        vault.forget_expired(x.c)
        sid = vault.store(x.c, name=name, member_id=x.p.member_id, machine=machine, grant=list(access),
                          hours=expires_hours, note=note, channel_id=ch["id"] if ch else None,
                          thread_id=thread_id, title=None, text="")
        s = vault.get(x.c, sid)
        rid = queue_on(x.c, machine, "secret_read", {
            "secret_id": sid, "path": path, "cwd": cwd, "keys": names, "machines": vault.machines(x.c, s)}, x.p)
    r = await finished(x, rid, wait)
    if r["status"] == "failed":
        raise ApiError(422, "failed", f"Your machine couldn't read it: {r['message']}")
    out = {"secret": sid, "item": s["item"], "version": s["version"], "job": rid, "done": r["status"] == "done"}
    if out["done"]:
        s = vault.get(x.c, sid)
        out |= {"access": vault.access(x.c, s["item"]), "unsealed": unsealed(x.c, s),
                "before": (before["version"], old_paths) if old_paths else None}
    return out


async def use(x: Call, *, secret: int | str, wait: float = 30) -> dict:
    """use_secret: a one-use ticket for `pointman secrets run <ticket> -- <command>` on the caller's machine, for 5
    minutes. {ticket, name, machine, sets: the variables it sets, or None for a file in $MB_SECRET_FILE}."""
    machine, _ = x.machine()
    s = find(x.c, secret, x.p)
    await sealed_here(x, s, machine, wait)
    with db.transaction(x.c):
        t = vault.ticket(x.c, s["id"], x.p.member_id, machine)
    info = db.loads(s["info"], {}) or {}
    # as `pointman secrets run` hands each over: variables for env and value items (a value's is its name), a file for
    # the rest (its path in $MB_SECRET_FILE)
    sets = (info.get("keys") or [s["name"]]) if info.get("kind") in ("env", "value") else None
    return {"ticket": t, "name": s["name"], "machine": machine, "sets": sets}


IMPLS = {**{f"SecretService.{fn.__name__}": fn
            for fn in (ListSecrets, GetSecret, UpdateSecret, RevokeSecret, RevealSecret, AskSecret)},
         **{f"SecretVersionService.{fn.__name__}": fn for fn in (CreateSecretVersion, SealSecretVersion)},
         **{f"SignInService.{fn.__name__}": fn for fn in (GetSignIn, AnswerSignIn)}}
