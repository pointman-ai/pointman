"""secrets_service.proto's SecretService, SecretVersionService and SignInService in core (TYPES-5): each call is
today's /v1 route underneath (v1/secrets.py), answered as the .proto's messages. Never a value: names, holders,
machines and sealed copies only, as /v1 has them. /v1's handles become MemberIds; who may use an item changes by
adding and taking away, each one /v1's own route. An agent's own (RevokeSecret not in an app, AskSecret: TYPES-7)
make /v1's and secret_requests' checks, through the same functions."""

from __future__ import annotations

import re
import time

import anyio

from pointman.v1 import common_pb2, refs_pb2, secrets_pb2, secrets_service_pb2

from ..server import board, db, names as core_names, oauth, secret_requests, vault
from ..server.v1 import secrets as v1_sec
from ..server.v1.common import ApiError, decode, encode, not_found
from ..server.v1.models import ExtensionSignInCode, NewSecret, Seal, Seals, SecretReveal
from . import jobparams, refs
from .permissions import signed
from .routes import Call
from .v1bits import link, checked, handle_of, members, paged_in_order, seconds, stamp, value

Secret, SecretVersion, SignIn = secrets_pb2.Secret, secrets_pb2.SecretVersion, secrets_pb2.SignIn


def secrets_pb(c, ws, items) -> tuple[list[secrets_pb2.Secret], common_pb2.Linked]:
    """/v1's SecretOuts as Secrets, with every member they name, once."""
    ids, summaries = members(c, [h for q in items for h in [q.created_by, *q.access, *(v.stored_by for v in q.versions),
                                                           *(e.by for e in q.log)]])
    own = core_names.secret_ids(c, ws, [q.name for q in items])   # their own ids (secret_5)
    out = []
    for q in items:
        s = Secret(name=q.name, id=f"secret_{own[q.name]}", kind=value(Secret.Kind, q.kind), keys=q.keys or [],
                   created_at=stamp(q.created_at), expired=q.expired, access=[ids[h] for h in q.access if h in ids],
                   machines=[refs_pb2.MachineRef(name=m) for m in q.machines])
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
                use.machine.name = e.machine
            if e.by in ids:
                use.by.CopyFrom(ids[e.by])
            s.log.append(use)
        out.append(s)
    return out, common_pb2.Linked(members=summaries)


def version_pb(item: str, v, ids) -> secrets_pb2.SecretVersion:
    out = SecretVersion(secret=refs_pb2.SecretRef(name=item), version=v.version,
                        status=value(SecretVersion.Status, v.status, "STATUS_"), at=stamp(v.at))
    if v.machine is not None:
        out.machine.name = v.machine
    if v.expires_at:
        out.expires_at.CopyFrom(stamp(v.expires_at))
    if v.stored_by in ids:
        out.stored_by.CopyFrom(ids[v.stored_by])
    return out


def one(x: Call, q):
    (s,), linked = secrets_pb(x.c, x.w.id, [q])
    return s, linked


def handle(c, ref) -> str:
    """A MemberRef as /v1's handle, a member that's there."""
    h = handle_of(c, ref)
    if h is None:
        raise not_found("member")
    return h


def pane_into(out: secrets_pb2.SignIn, pane: dict | None) -> None:
    """A sign-in's pane to sign in in (EXT-156), {open, target}, onto its SignIn."""
    if pane:
        out.pane.open = pane["open"]
        out.pane.target.update(pane.get("target") or {})


def sign_in_pb(q) -> secrets_pb2.SignIn:
    out = SignIn(state=value(SignIn.State, q.state, "STATE_"), waits=q.waits)
    if q.id:
        out.id = q.id
    if q.job:
        out.job.id = q.job
    for name, field in (("url", "url"), ("prompt", "prompt"), ("code", "code"), ("item", "secret"),
                        ("version", "version"), ("error", "error"), ("note", "note")):
        if getattr(q, name) is not None:
            if field == "secret":
                out.secret.name = q.item
            else:
                setattr(out, field, getattr(q, name))
    pane_into(out, q.pane)
    return out


def ListSecrets(req: secrets_service_pb2.ListSecretsRequest, x: Call):
    some, more = paged_in_order(v1_sec.list_secrets(w=x.w, p=x.p, c=x.c), lambda q: q.name, req.page, 200, 200)
    secrets, linked = secrets_pb(x.c, x.w.id, some)
    out = secrets_service_pb2.ListSecretsResponse(secrets=secrets, linked=linked)
    if more:
        out.page.next = more
    return link(x, out)


def GetSecret(req: secrets_service_pb2.GetSecretRequest, x: Call):
    s, linked = one(x, v1_sec.get_secret(req.secret.name, req.log_limit if req.HasField("log_limit") else 200,
                                           w=x.w, p=x.p, c=x.c))
    return link(x, secrets_service_pb2.GetSecretResponse(secret=s, linked=linked))


def UpdateSecret(req: secrets_service_pb2.UpdateSecretRequest, x: Call):
    name = req.secret.name
    v1_sec.may_manage(x.c, x.w, x.p, v1_sec.item_row(x.c, x.w, x.p, name))
    for ref in req.access_add:
        v1_sec.give_access(name, handle(x.c, ref), w=x.w, p=x.p, c=x.c)
    for ref in req.access_remove:
        v1_sec.remove_access(name, handle(x.c, ref), w=x.w, p=x.p, c=x.c)
    s, linked = one(x, v1_sec.get_secret(name, 200, w=x.w, p=x.p, c=x.c))
    return link(x, secrets_service_pb2.UpdateSecretResponse(secret=s, linked=linked))


def RevokeSecret(req: secrets_service_pb2.RevokeSecretRequest, x: Call):
    """A person in an app revokes as /v1 does (whoever stored it, or owners and admins); anyone else as revoke_secret
    does: the whole item only whoever stored it first. One member's access is revoke_secret's for everyone."""
    if req.HasField("member"):
        return take_away(req, x)
    if x.p.token_kind == "app":
        return secrets_service_pb2.RevokeSecretResponse(saved=v1_sec.revoke_secret(req.secret.name, w=x.w, p=x.p,
                                                                                   c=x.c))
    row = v1_sec.item_row(x.c, x.w, x.p, req.secret.name)
    if row["created_by"] != x.p.member_id:
        raise ApiError(403, "forbidden", f"only @{board.member(x.c, row['created_by'])['handle']} (who stored it) or a "
                                         "person in the app can revoke all of it: give `member` to take away one "
                                         "member's access")
    with db.transaction(x.c):
        saved = vault.revoke(x.c, req.secret.name, x.p.member_id, "@" + x.p.handle)
    return secrets_service_pb2.RevokeSecretResponse(saved=saved)


def take_away(req: secrets_service_pb2.RevokeSecretRequest, x: Call):
    """revoke_secret with a handle: anyone with access takes a member's away, and anyone gives up their own."""
    name = req.secret.name
    v1_sec.item_row(x.c, x.w, x.p, name)
    m = board.member_by_handle(x.c, handle(x.c, req.member))
    if m is None:
        raise not_found("member")
    if m["id"] != x.p.member_id and not vault.may_use_item(x.c, name, x.p.member_id):
        raise ApiError(403, "forbidden", f"only someone with access to {name} can change who has it")
    try:
        with db.transaction(x.c):
            vault.take_away(x.c, name, m["id"], x.p.member_id, "@" + x.p.handle)
    except board.BoardError as e:
        raise ApiError(400, "invalid_request", str(e)) from None
    return secrets_service_pb2.RevokeSecretResponse()


async def RevealSecret(req: secrets_service_pb2.RevealSecretRequest, x: Call):
    got = await v1_sec.reveal_secret(req.secret.name, SecretReveal(signed=signed(req.signed)), x.request, w=x.w, p=x.p)
    return secrets_service_pb2.RevealSecretResponse(sealed=got.sealed, machine=refs_pb2.MachineRef(name=got.machine))


def AskSecret(req: secrets_service_pb2.AskSecretRequest, x: Call):
    """secret_requests.request posts the ask in the channel itself, a card for the owners (or, when it's in
    the vault already, a decision for whoever stored it)."""
    ch = where(x.c, x.p, decode("channel", req.channel.id))
    try:
        with db.transaction(x.c):
            fields = [{"name": f.name, "plain": f.plain, "optional": f.optional,
                       **({"title": f.title} if f.HasField("title") else {})} for f in req.fields]
            mid = secret_requests.request(x.c, x.p.member_id, req.secret.name, req.why, ch["id"], fields, req.title)
            board.in_channel(x.c, x.p.member_id, ch["id"], "posting")
            stored = "secret_access" in (db.loads(board.message(x.c, mid)["meta"], {}) or {})
    except board.BoardError as e:
        raise ApiError(400, "invalid_request", str(e)) from None
    return secrets_service_pb2.AskSecretResponse(post=refs_pb2.PostRef(id=encode("post", mid)), stored=stored)


def CreateSecretVersion(req: secrets_service_pb2.CreateSecretVersionRequest, x: Call):
    body = checked(NewSecret, name=req.secret.name, access=[handle(x.c, ref) for ref in req.access],
                   expires_hours=req.expires_in.ToTimedelta().total_seconds() / 3600 if req.HasField("expires_in")
                   else None, note=req.note, request=req.request.id if req.HasField("request") else None,
                   channel=req.channel.id if req.HasField("channel") else None,
                   post=req.post.id if req.HasField("post") else None)
    made = v1_sec.make_secret(body, w=x.w, p=x.p, c=x.c)
    version = SecretVersion(id=made.id, secret=refs_pb2.SecretRef(name=made.item),
                            status=SecretVersion.STATUS_READING)
    if made.version is not None:
        version.version = made.version
    return secrets_service_pb2.CreateSecretVersionResponse(
        secret_version=version, seal_to=[secrets_pb2.SealTarget(machine=refs_pb2.MachineRef(name=t.machine), key=t.key)
                                          for t in made.seal_to])


def SealSecretVersion(req: secrets_service_pb2.SealSecretVersionRequest, x: Call):
    s = vault.get(x.c, decode("secret", req.secret_version.id))
    if s is not None and s["item"] != req.secret.name:   # the version of another item: as one that isn't there
        raise not_found("secret")
    body = checked(Seals, seals=[Seal(machine=x_.machine.name, sealed=x_.sealed) for x_ in req.seals])
    secret, linked = one(x, v1_sec.store_seals(req.secret_version.id, body, w=x.w, p=x.p, c=x.c))
    return link(x, secrets_service_pb2.SealSecretVersionResponse(secret=secret, linked=linked))


def GetSignIn(req: secrets_service_pb2.GetSignInRequest, x: Call):
    return secrets_service_pb2.GetSignInResponse(sign_in=sign_in_pb(
        v1_sec.get_sign_in(req.sign_in.id, w=x.w, p=x.p, c=x.c)))


def AnswerSignIn(req: secrets_service_pb2.AnswerSignInRequest, x: Call):
    q = v1_sec.sign_in_code(req.sign_in.id, checked(ExtensionSignInCode, code=req.code), w=x.w, p=x.p, c=x.c)
    return secrets_service_pb2.AnswerSignInResponse(sign_in=sign_in_pb(q))


def CheckSignIn(req: secrets_service_pb2.CheckSignInRequest, x: Call):
    v1_sec.check_sign_in(req.hash, w=x.w, p=x.p, c=x.c)
    return secrets_service_pb2.CheckSignInResponse()


def OpenSignIn(req: secrets_service_pb2.OpenSignInRequest, x: Call):
    key, base = v1_sec.open_sign_in(req.hash, w=x.w, p=x.p, c=x.c)
    base = base or x.ctx.base_url(x.request)
    return secrets_service_pb2.OpenSignInResponse(url=f"{base}/oauth/go/{req.hash}?k={key}")


async def FinishSignIn(req: secrets_service_pb2.FinishSignInRequest, x: Call):
    """Its node's job, once it's done or for oauth.CALLBACK_WAIT seconds, as the callback page used to wait (MB-820)."""
    rid, sid = v1_sec.finish_sign_in(req.token, w=x.w, p=x.p, c=x.c)
    await finished(x, rid, oauth.CALLBACK_WAIT)
    return secrets_service_pb2.FinishSignInResponse(sign_in=sign_in_pb(v1_sec.finished_sign_in(x.c, rid, sid)))


# ---------------------------------------------------------------- on the caller's own machine (TYPES-14)
# ShareSecret's, StoreSecret's, SaveSecret's and UseSecret's work (options.proto `from_machine`), once hand-written MCP
# tools. The caller's machine and folder are x.machine()'s, never the request's.

MAX_WAIT = 120   # seconds a call waits at most for a machine to read, seal or save


def queue_on(x: Call, machine: str, kind: str, params: dict) -> int:
    """A job for one machine's node, as the caller, in its workspace."""
    t = db.now()
    return x.c.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine_id, workspace_id,
                                                created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                       (kind, db.dumps(jobparams.params(kind, params)), x.p.handle, x.p.member_id,
                        core_names.known_machine(x.c, machine), x.w.id, t, t)).fetchone()[0]


async def finished(x: Call, rid: int, wait: float):
    """The job once its machine has finished it, or as it stands after `wait` seconds."""
    deadline = time.monotonic() + max(0, min(wait, MAX_WAIT))
    changes = getattr(x.ctx, "changes", None)
    while True:
        seen = changes.jobs if changes else None
        r = x.c.execute(f"{core_names.JOBS} WHERE id = ?", (rid,)).fetchone()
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


def where(c, p, channel_id: int | None, in_thread: int | None = None):
    """The channel a card or a share is posted in, if the caller may read and post there (not archived); in_thread: a
    post in it, whose thread the share's announcement replies in."""
    if channel_id is None:
        raise ApiError(422, "invalid_request", "Say where: channel=<ch_N>.")
    ch = board.channel(c, channel_id)
    if not board.can_see(c, ch, p.member_id):
        raise ApiError(403, "forbidden", board.unseen(ch))
    board.writable(c, ch["id"])
    if in_thread is not None:
        m = c.execute("SELECT channel_id FROM messages WHERE id = ? AND deleted = 0", (in_thread,)).fetchone()
        if m is None or m["channel_id"] != ch["id"]:
            raise ApiError(422, "invalid_request", f"in_thread: post_{in_thread} isn't a post in ch_{ch['id']}.")
    return ch


def unsealed(c, s) -> list[str]:
    """The machines a secret is for that aren't approved for secrets yet, so it isn't sealed for them."""
    return [m for m in vault.machines(c, s) if m not in vault.machine_keys(c, [m])]


async def share(x: Call, *, path: str, to: list[int], channel_id: int | None = None, in_thread: int | None = None,
                text: str = "", keys=None, expires_hours: float | None = None, wait: float = 30) -> dict:
    """share_secret: a one-off share the caller's machine reads from `path` and seals for `to`'s machines, announced
    in the channel (in_thread: as a reply in that post's thread). {secret, job, done, channel} and, once done, {name,
    post, recipients, unsealed}."""
    machine, cwd = x.machine()
    ch = where(x.c, x.p, channel_id, in_thread)
    if not to:
        raise ApiError(422, "invalid_request", "Say who may save it: to=['@handle'].")
    names = variable_names(keys)
    with db.transaction(x.c):
        vault.forget_expired(x.c)
        sid = vault.create(x.c, shared_by=x.p.member_id, machine=machine, recipients=list(dict.fromkeys(to)),
                           channel_id=ch["id"], in_thread=in_thread, text=text, hours=expires_hours)
        rid = queue_on(x, machine, "secret_read", {
            "secret_id": sid, "path": path, "cwd": cwd, "keys": names,
            "machines": vault.machines(x.c, vault.get(x.c, sid))})
    r = await finished(x, rid, wait)
    if r["status"] == "failed":
        raise ApiError(422, "failed", f"The Mac couldn't share it: {r['message']}")
    out = {"secret": sid, "job": rid, "done": r["status"] == "done", "channel": ch["id"]}
    if out["done"]:
        s = vault.get(x.c, sid)
        out |= {"name": s["name"], "post": s["message_id"], "recipients": vault.recipients(s),
                "unsealed": unsealed(x.c, s)}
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
        rid = queue_on(x, source, "secret_reseal", {"secret_id": s["id"], "machines": [machine]})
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
        rid = queue_on(x, machine, "secret_save",
                       {"secret_id": s["id"], "path": path, "cwd": cwd, "overwrite": overwrite})
    r = await finished(x, rid, wait)
    if r["status"] == "failed":
        raise ApiError(422, "failed", f"Your machine couldn't save it: {r['message']}")
    return {"job": rid, "done": r["status"] == "done", "machine": machine, "said": r["message"],
            "version": s["version"] if s["item"] else None, "secret": s["id"]}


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
                note: str = "", channel_id: int | None = None, wait: float = 30) -> dict:
    """store_secret with a path: a new version of a vault item, read and sealed by the caller's machine. {secret,
    item, version, job, done} and, once done, {access, unsealed, before: (version, where it was saved) or None}."""
    machine, cwd = x.machine()
    names = variable_names(keys)
    ch = where(x.c, x.p, channel_id) if channel_id is not None else None
    before = vault.current(x.c, name)
    old_paths = vault.saved_at(x.c, secret_id=before["id"]) if before else []
    with db.transaction(x.c):
        vault.forget_expired(x.c)
        sid = vault.store(x.c, name=name, member_id=x.p.member_id, machine=machine, grant=list(access),
                          hours=expires_hours, note=note, channel_id=ch["id"] if ch else None, text="")
        s = vault.get(x.c, sid)
        rid = queue_on(x, machine, "secret_read", {
            "secret_id": sid, "path": path, "cwd": cwd, "keys": names, "machines": vault.machines(x.c, s)})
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
    return {"ticket": t, "name": s["name"], "machine": machine, "sets": sets, "secret": s["id"],
            "expires_at": db.now() + vault.TICKET_SECONDS}


def wait_of(req, default: float = 30) -> float:
    return seconds(req.wait) if req.HasField("wait") else default


async def ShareSecret(req: secrets_service_pb2.ShareSecretRequest, x: Call):
    got = await share(x, path=req.path, to=[refs.number(r.id) for r in req.to],
                      channel_id=refs.number(req.channel.id) if req.HasField("channel") else None,
                      in_thread=refs.number(req.in_thread.id) if req.HasField("in_thread") else None,
                      text=req.text, keys=list(req.keys),
                      expires_hours=seconds(req.expires_in) / 3600 if req.HasField("expires_in") else None,
                      wait=wait_of(req))
    out = secrets_service_pb2.ShareSecretResponse(share=refs_pb2.SecretVersionRef(id=encode("secret", got["secret"])))
    if not got["done"]:
        out.job.id = encode("job", got["job"])
        return link(x, out)
    out.post.id = encode("post", got["post"])
    out.to.extend(refs_pb2.MemberRef(id=encode("member", m)) for m in got["recipients"])
    out.unsealed.extend(refs_pb2.MachineRef(name=m) for m in got["unsealed"])
    return link(x, out)


async def StoreSecret(req: secrets_service_pb2.StoreSecretRequest, x: Call):
    refs.fill(req, x)   # (the vault keeps items by name)
    name = req.secret.name.strip()
    people = [refs.number(r.id) for r in req.access]
    out = secrets_service_pb2.StoreSecretResponse()
    if not req.HasField("path"):
        give(x.c, name, people, x.p)
    else:
        got = await store(x, name=name, path=req.path, keys=list(req.keys), access=people,
                          expires_hours=seconds(req.expires_in) / 3600 if req.HasField("expires_in") else None,
                          note=req.note, channel_id=refs.number(req.channel.id) if req.HasField("channel") else None,
                          wait=wait_of(req))
        if not got["done"]:
            out.job.id = encode("job", got["job"])
        else:
            out.stored.id = encode("secret", got["secret"])
            out.unsealed.extend(refs_pb2.MachineRef(name=m) for m in got["unsealed"])
            out.saved_before.extend((got["before"] or (None, []))[1])
    item, _ = one(x, v1_sec.get_secret(name, 20, w=x.w, p=x.p, c=x.c))   # its last few uses
    out.secret.CopyFrom(item)
    return link(x, out)


def secret_named(req, x) -> int | str:
    """SaveSecret's and UseSecret's secret: a version by its number, or a vault item by its name (its current
    version), as find() takes them."""
    if req.HasField("share"):
        return refs.number(req.share.id)
    refs.fill(req, x)
    return req.item.name


async def SaveSecret(req: secrets_service_pb2.SaveSecretRequest, x: Call):
    got = await save(x, secret=secret_named(req, x), path=req.path, overwrite=req.overwrite, wait=wait_of(req))
    out = secrets_service_pb2.SaveSecretResponse(share=refs_pb2.SecretVersionRef(id=encode("secret", got["secret"])))
    if got["done"]:
        out.saved = got["said"]
    else:
        out.job.id = encode("job", got["job"])
    return link(x, out)


async def UseSecret(req: secrets_service_pb2.UseSecretRequest, x: Call):
    got = await use(x, secret=secret_named(req, x), wait=wait_of(req))
    out = secrets_service_pb2.UseSecretResponse(ticket=got["ticket"], machine=refs_pb2.MachineRef(name=got["machine"]),
                                                sets=got["sets"] or [], expires_at=stamp(got["expires_at"]))
    return link(x, out)


IMPLS = {**{f"SecretService.{fn.__name__}": fn
            for fn in (ListSecrets, GetSecret, UpdateSecret, RevokeSecret, RevealSecret, AskSecret, ShareSecret,
                       StoreSecret, SaveSecret, UseSecret)},
         **{f"SecretVersionService.{fn.__name__}": fn for fn in (CreateSecretVersion, SealSecretVersion)},
         **{f"SignInService.{fn.__name__}": fn
            for fn in (GetSignIn, AnswerSignIn, FinishSignIn, CheckSignIn, OpenSignIn)}}
