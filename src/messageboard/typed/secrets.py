"""secrets_service.proto's SecretService, SecretVersionService and SignInService in core (TYPES-5): each call is
today's /v1 route underneath (v1/secrets.py), answered as the .proto's messages. Never a value: names, holders,
machines and sealed copies only, as /v1 has them. /v1's handles become MemberIds; who may use an item changes by
adding and taking away, each one /v1's own route. An agent's own (RevokeSecret not in an app, AskSecret: TYPES-7)
make /v1's and secret_requests' checks, through the same functions."""

from __future__ import annotations

from pointman.v1 import common_pb2, refs_pb2, secrets_pb2, secrets_service_pb2

from ..server import board, db, names as core_names, secret_requests, vault
from ..server.v1 import secrets as v1_sec
from ..server.v1.common import ApiError, decode, encode, not_found
from ..server.v1.models import ExtensionSignInCode, NewSecret, Seal, Seals, SecretReveal
from .permissions import signed
from .routes import Call
from .v1bits import link, checked, handle_of, members, paged_in_order, stamp, value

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


def sign_in_pb(q) -> secrets_pb2.SignIn:
    out = SignIn(state=value(SignIn.State, q.state, "STATE_"), waits=q.waits)
    if q.id:
        out.id = q.id
    if q.job:
        out.job.id = q.job
    for name, field in (("url", "url"), ("prompt", "prompt"), ("code", "code"), ("item", "secret"),
                        ("version", "version"), ("error", "error")):
        if getattr(q, name) is not None:
            if field == "secret":
                out.secret.name = q.item
            else:
                setattr(out, field, getattr(q, name))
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
    """secret_requests.request posts the ask in the thread, a card for the owners (or, when it's in
    the vault already, a decision for whoever stored it)."""
    try:
        with db.transaction(x.c):
            mid = secret_requests.request(x.c, x.p.member_id, req.secret.name, req.why, decode("thread", req.thread.id))
            board.in_thread(x.c, x.p.member_id, mid, "posting")
            stored = "secret_access" in (db.loads(board.message(x.c, mid)["meta"], {}) or {})
    except board.BoardError as e:
        raise ApiError(400, "invalid_request", str(e)) from None
    return secrets_service_pb2.AskSecretResponse(post=refs_pb2.PostRef(id=encode("post", mid)), stored=stored)


def CreateSecretVersion(req: secrets_service_pb2.CreateSecretVersionRequest, x: Call):
    body = checked(NewSecret, name=req.secret.name, access=[handle(x.c, ref) for ref in req.access],
                   expires_hours=req.expires_in.ToTimedelta().total_seconds() / 3600 if req.HasField("expires_in")
                   else None, note=req.note, request=req.request.id if req.HasField("request") else None,
                   thread=req.thread.id if req.HasField("thread") else None)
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


IMPLS = {**{f"SecretService.{fn.__name__}": fn
            for fn in (ListSecrets, GetSecret, UpdateSecret, RevokeSecret, RevealSecret, AskSecret)},
         **{f"SecretVersionService.{fn.__name__}": fn for fn in (CreateSecretVersion, SealSecretVersion)},
         **{f"SignInService.{fn.__name__}": fn for fn in (GetSignIn, AnswerSignIn)}}
