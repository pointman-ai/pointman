"""you_service.proto in core (TYPES-5): who you are, your picture, your apps, devices and the machines you added, outside
any workspace (Call.w is None). Each call is today's /v1 route underneath, answered as the .proto's messages; an
agent's own (UpdateMe, GenerateAvatar: TYPES-7) rename and describe you (board.rename, board.set_description) and
draw your picture (avatars.generate). A new device's sign-in (CreateApp) takes no token, so /next leaves it out until
that's reviewed (options.proto)."""

from __future__ import annotations

import asyncio

import pydantic
from fastapi import Response

from pointman.v1 import refs_pb2, people_pb2, signed_pb2, you_pb2, you_service_pb2

from ..server import avatars, board, db
from ..server.v1 import people as v1_people
from ..server.v1 import terminals as v1_terminals
from ..server.v1.common import ApiError
from ..server.v1.models import (DeviceSettings, DeviceSigned, Grant, GrantDevice, NewDevice, NewNode, NewPairing, Pair,
                                PushDevice, Signed)
from .convert import stamp
from .routes import Call
from .v1bits import members
from .workspaces import KINDS, given, paged, workspace_pb


def v1(model, **given):
    """One of /v1's bodies, from what came in: what it refuses (a blank name) is a 422, as /v1's own would be."""
    try:
        return model(**given)
    except pydantic.ValidationError as e:
        first = e.errors()[0]
        raise ApiError(422, "invalid_request", f"{'.'.join(str(p) for p in first['loc'])}: {first['msg']}") from None


def app_pb(a) -> you_pb2.App:
    out = you_pb2.App(id=a.id, name=a.name, current=a.current, device=a.device)
    if a.created_at:
        out.created_at.CopyFrom(stamp(a.created_at))
    if a.last_used_at:
        out.last_used_at.CopyFrom(stamp(a.last_used_at))
    return out


def me_pb(m) -> you_pb2.Me:
    """Today's MeOut as Me."""
    out = you_pb2.Me(id=m.id, kind=KINDS.get(m.kind, 0), handle=m.handle, name=m.name,
                     workspaces=[workspace_pb(w) for w in m.workspaces])
    if m.description is not None:
        out.description = m.description
    if m.avatar_url:
        out.avatar_url = m.avatar_url
    if m.app is not None:
        out.app.CopyFrom(app_pb(m.app))
    return out


DEVICE_KINDS = {"mobile": people_pb2.Device.KIND_MOBILE, "desktop": people_pb2.Device.KIND_DESKTOP,
                "machine": people_pb2.Device.KIND_MACHINE}
DEVICE_STATES = {"waiting": people_pb2.Device.STATE_WAITING, "root": people_pb2.Device.STATE_ROOT,
                 "joined": people_pb2.Device.STATE_JOINED}


def short_names(x: Call) -> dict[str, str]:
    """The caller's devices' short names in pane addresses (iphone, a second alike iphone-2), by their ids: a machine's
    own key has none."""
    from ..server import pane_agents
    return {f"dev_{d['id']}": d["slug"] for d in pane_agents.devices_of(x.c, x.p.member_id)}


def device_pb(d, short: dict[str, str]) -> people_pb2.Device:
    """Today's DeviceOut as a Device: /v1's name is its label, and its short name (`short_names`) its name."""
    out = people_pb2.Device(id=d.id, label=d.name, name=short.get(d.id, ""), kind=DEVICE_KINDS.get(d.kind, 0),
                            fingerprint=d.fingerprint, state=DEVICE_STATES.get(d.state, 0), created_at=stamp(d.created_at),
                            key=d.key, current=d.current, shares=d.shares,
                            roots_on=[refs_pb2.MachineRef(name=m) for m in d.roots_on])
    if d.approved_by:
        out.approved_by = d.approved_by
    if d.app:
        out.app.id = d.app
    return out


def machine_pb(m) -> you_pb2.MyMachine:
    out = you_pb2.MyMachine(machine=refs_pb2.MachineRef(name=m.machine), created_at=stamp(m.created_at))
    if m.app:
        out.app.id = m.app
    if m.last_seen_at:
        out.last_seen_at.CopyFrom(stamp(m.last_seen_at))
    return out


def signed(s: signed_pb2.Signed) -> DeviceSigned:
    return v1(DeviceSigned, signed=v1(Signed, device=s.device, payload=s.payload, signature=s.signature))


# ---------------------------------------------------------------- you


def GetMe(req: you_service_pb2.GetMeRequest, x: Call) -> you_service_pb2.GetMeResponse:
    return you_service_pb2.GetMeResponse(me=me_pb(v1_people.me(x.request, x.p, x.c)))


def UpdateMe(req: you_service_pb2.UpdateMeRequest, x: Call) -> you_service_pb2.UpdateMeResponse:
    """board.rename and board.set_description, as /v1's PATCH /me calls them: a
    handle at most once a day. A name not given follows the handle when it was the handle."""
    paths = given(req.changes, req.update_mask, {"handle", "name", "description"}, "your handle, name or description")
    ch = req.changes
    for field in ("handle", "name"):
        if field in paths and not getattr(ch, field):
            raise ApiError(422, "invalid_request", f"changes.{field}: yours can't be empty")
    try:
        with db.transaction(x.c):
            if {"handle", "name"} & paths:
                handle = ch.handle if "handle" in paths else board.member(x.c, x.p.member_id)["handle"]
                board.rename(x.c, x.p.member_id, handle, ch.name if "name" in paths else None)
            if "description" in paths:
                board.set_description(x.c, x.p.member_id, ch.description)
    except board.BoardError as e:
        raise ApiError(400, "invalid_request", str(e)) from None
    return you_service_pb2.UpdateMeResponse(me=me_pb(v1_people.me(x.request, x.p, x.c)))


async def UpdateAvatar(req: you_service_pb2.UpdateAvatarRequest, x: Call) -> you_service_pb2.UpdateAvatarResponse:
    """/v1's PUT …/avatar takes the photo as the body; here it's the request's bytes, kept the same way."""
    try:
        webp = await asyncio.to_thread(avatars.square, req.changes.image)
        await asyncio.to_thread(avatars.store, x.c, x.ctx.storage, x.p.member_id, webp)
    except avatars.AvatarError as e:
        raise ApiError(400, "invalid_request", str(e)) from None
    url = v1_people.me(x.request, x.p, x.c).avatar_url
    return you_service_pb2.UpdateAvatarResponse(avatar=you_pb2.Avatar(url=url) if url else you_pb2.Avatar())


def DeleteAvatar(req: you_service_pb2.DeleteAvatarRequest, x: Call) -> you_service_pb2.DeleteAvatarResponse:
    v1_people.remove_avatar(x.request, x.p, x.c)
    return you_service_pb2.DeleteAvatarResponse()


async def GenerateAvatar(req: you_service_pb2.GenerateAvatarRequest, x: Call) -> you_service_pb2.GenerateAvatarResponse:
    """generate_avatar's: avatars.generate draws it (up to 3 minutes), avatars.store keeps it as an upload is kept."""
    try:
        webp = await asyncio.to_thread(avatars.generate, req.description)
        await asyncio.to_thread(avatars.store, x.c, x.ctx.storage, x.p.member_id, webp)
    except avatars.AvatarError as e:
        raise ApiError(400, "invalid_request", f"couldn't draw it: {e}") from None
    url = v1_people.me(x.request, x.p, x.c).avatar_url
    return you_service_pb2.GenerateAvatarResponse(avatar=you_pb2.Avatar(url=url) if url else you_pb2.Avatar())


def GetMyProgress(req: you_service_pb2.GetMyProgressRequest, x: Call) -> you_service_pb2.GetMyProgressResponse:
    g = v1_people.my_progress(req.utc_offset_minutes, p=x.p, c=x.c)
    out = you_pb2.MyProgress(days_on_board=g.days_on_board, days_in_a_row=g.days_in_a_row,
                           decisions_answered=g.decisions_answered, posts=g.posts, joined=g.joined,
                           unlock_all=g.unlock_all)
    if g.invite_url:
        out.invite_url = g.invite_url
    return you_service_pb2.GetMyProgressResponse(my_progress=out)


ENVIRONMENTS = {you_pb2.PushToken.ENVIRONMENT_UNSPECIFIED: "production",
                you_pb2.PushToken.ENVIRONMENT_PRODUCTION: "production",
                you_pb2.PushToken.ENVIRONMENT_DEVELOPMENT: "development"}


def CreatePushToken(req: you_service_pb2.CreatePushTokenRequest, x: Call) -> you_service_pb2.CreatePushTokenResponse:
    t = req.push_token
    body = v1(PushDevice, token=t.token, device_name=t.device_name if t.HasField("device_name") else None,
              environment=ENVIRONMENTS[t.environment], topic=t.topic if t.HasField("topic") else None)
    done = v1_people.register_push(body, x.request, x.p, x.c)
    kept = you_pb2.PushToken()
    kept.CopyFrom(t)
    kept.environment = (you_pb2.PushToken.ENVIRONMENT_DEVELOPMENT if body.environment == "development"
                        else you_pb2.PushToken.ENVIRONMENT_PRODUCTION)
    return you_service_pb2.CreatePushTokenResponse(push_token=kept, enabled=done.enabled)


def CreatePairing(req: you_service_pb2.CreatePairingRequest, x: Call) -> you_service_pb2.CreatePairingResponse:
    name = req.pairing.name if req.pairing.HasField("name") else None
    made = v1_people.new_pairing(v1(NewPairing, name=name), x.request, x.p, x.c)
    out = you_pb2.Pairing(code=made.code, link=made.link, expires_at=stamp(made.expires_at))
    if name is not None:
        out.name = name
    return you_service_pb2.CreatePairingResponse(pairing=out)


# ---------------------------------------------------------------- apps


def CreateApp(req: you_service_pb2.CreateAppRequest, x: Call) -> you_service_pb2.CreateAppResponse:
    """A new device signs in with no token: a pairing code or a grant, traded through /v1's own calls, so a wrong one
    counts against its address there."""
    name = req.app.name or None
    if req.WhichOneof("credential") == "pairing_code":
        if req.HasField("device_kind"):
            raise ApiError(422, "invalid_request", "device_kind: a grant's, not a pairing's")
        made = v1_people.pair(v1(Pair, code=req.pairing_code, name=name), x.request, x.c)
        token, handle, workspace = made.token, made.member, None
    else:
        kind = {people_pb2.Device.KIND_MOBILE: "mobile", people_pb2.Device.KIND_DESKTOP: "desktop"}.get(req.device_kind)
        if kind is None or name is None:
            raise ApiError(422, "invalid_request", "with a grant: device_kind (mobile or desktop) and app.name")
        made = v1_people.redeem_grant(v1(Grant, grant=req.grant, device=v1(GrantDevice, name=name, kind=kind)),
                                      x.request, x.c)
        token, handle, workspace = made.token, made.member.handle, made.workspace
    p = x.ctx.principal_for_token(x.c, token)
    _, [member] = members(x.c, [handle])
    out = you_service_pb2.CreateAppResponse(app=app_pb(next(a for a in v1_people.list_apps(p, x.c) if a.current)),
                                            token=token, member=member)
    if workspace:
        out.workspace.id = workspace
    return out


def ListApps(req: you_service_pb2.ListAppsRequest, x: Call) -> you_service_pb2.ListAppsResponse:
    items, page = paged(v1_people.list_apps(x.p, x.c), req.page)
    return you_service_pb2.ListAppsResponse(apps=[app_pb(a) for a in items], page=page)


def DeleteApp(req: you_service_pb2.DeleteAppRequest, x: Call) -> you_service_pb2.DeleteAppResponse:
    v1_people.sign_out_app(req.app.id, x.request, x.p, x.c)
    return you_service_pb2.DeleteAppResponse()


# ---------------------------------------------------------------- devices


def one_device(x: Call, device: str) -> people_pb2.Device:
    """One of your devices as ListDevices has it."""
    d = next((d for d in v1_terminals.list_devices(x.p, x.c) if d.id == device), None)
    if d is None:
        raise ApiError(404, "not_found", "device not found")
    return device_pb(d, short_names(x))


def ListDevices(req: you_service_pb2.ListDevicesRequest, x: Call) -> you_service_pb2.ListDevicesResponse:
    items, page = paged(v1_terminals.list_devices(x.p, x.c), req.page)
    short = short_names(x)
    return you_service_pb2.ListDevicesResponse(devices=[device_pb(d, short) for d in items], page=page)


def CreateDevice(req: you_service_pb2.CreateDeviceRequest, x: Call) -> you_service_pb2.CreateDeviceResponse:
    d = req.device
    if d.HasField("shares") and d.shares:
        raise ApiError(422, "invalid_request", "device.shares: a new device keeps its own panes; share them with "
                                               "UpdateDevice once it's in")
    if d.kind == people_pb2.Device.KIND_MACHINE:
        raise ApiError(422, "invalid_request", "device.kind: a machine's own key is its node's to register")
    kind = {people_pb2.Device.KIND_MOBILE: "mobile", people_pb2.Device.KIND_DESKTOP: "desktop"}.get(d.kind)
    response = Response()
    made = v1_terminals.add_device(v1(NewDevice, name=d.label, key=d.key, kind=kind), x.request, response, x.p, x.c)
    return you_service_pb2.CreateDeviceResponse(device=device_pb(made, short_names(x)),
                                                existed=response.status_code == 200)


def UpdateDevice(req: you_service_pb2.UpdateDeviceRequest, x: Call) -> you_service_pb2.UpdateDeviceResponse:
    paths = given(req.changes, req.update_mask, {"shares"}, "only whether it shares its panes changes")
    if paths:
        v1_terminals.set_device(req.device.id, DeviceSettings(share_panes=req.changes.shares), x.p, x.c)
    return you_service_pb2.UpdateDeviceResponse(device=one_device(x, req.device.id))


def DeleteDevice(req: you_service_pb2.DeleteDeviceRequest, x: Call) -> you_service_pb2.DeleteDeviceResponse:
    v1_terminals.remove_device(req.device.id, x.p, x.c)
    return you_service_pb2.DeleteDeviceResponse()


def JoinDevice(req: you_service_pb2.JoinDeviceRequest, x: Call) -> you_service_pb2.JoinDeviceResponse:
    d = v1_terminals.join_device(req.device.id, signed(req.signed), x.p, x.c)
    return you_service_pb2.JoinDeviceResponse(device=device_pb(d, short_names(x)))


def LeaveDevice(req: you_service_pb2.LeaveDeviceRequest, x: Call) -> you_service_pb2.LeaveDeviceResponse:
    d = v1_terminals.leave_device(req.device.id, signed(req.signed), x.p, x.c)
    return you_service_pb2.LeaveDeviceResponse(device=device_pb(d, short_names(x)))


# ---------------------------------------------------------------- machines you added


def ListMyMachines(req: you_service_pb2.ListMyMachinesRequest, x: Call) -> you_service_pb2.ListMyMachinesResponse:
    items, page = paged(v1_people.list_my_nodes(x.p, x.c), req.page)
    return you_service_pb2.ListMyMachinesResponse(my_machines=[machine_pb(m) for m in items], page=page)


def CreateMyMachine(req: you_service_pb2.CreateMyMachineRequest, x: Call) -> you_service_pb2.CreateMyMachineResponse:
    made = v1_people.add_node(v1(NewNode, name=req.my_machine.machine.name), x.request, x.p, x.c)
    m = next(m for m in v1_people.list_my_nodes(x.p, x.c) if m.machine == made.machine)
    return you_service_pb2.CreateMyMachineResponse(my_machine=machine_pb(m), token=made.token)


def DeleteMyMachine(req: you_service_pb2.DeleteMyMachineRequest, x: Call) -> you_service_pb2.DeleteMyMachineResponse:
    v1_people.remove_node(req.machine.name, x.p, x.c)
    return you_service_pb2.DeleteMyMachineResponse()


IMPLS = {
    **{f"MeService.{fn.__name__}": fn for fn in (GetMe, UpdateMe, UpdateAvatar, DeleteAvatar, GenerateAvatar,
                                                  GetMyProgress, CreatePushToken, CreatePairing)},
    **{f"AppService.{fn.__name__}": fn for fn in (CreateApp, ListApps, DeleteApp)},
    **{f"DeviceService.{fn.__name__}": fn for fn in (ListDevices, CreateDevice, UpdateDevice, DeleteDevice, JoinDevice,
                                                      LeaveDevice)},
    **{f"MyMachineService.{fn.__name__}": fn for fn in (ListMyMachines, CreateMyMachine, DeleteMyMachine)},
}
