"""config_service.proto's ConfigService in core (TYPES-5): each call is today's /v1 route underneath (v1/config.py),
answered as the .proto's messages. A setting's value stays JSON (the clients define each setting); a conflict's
`current` is the typed Config too."""

from __future__ import annotations

from google.protobuf import json_format

from pointman.v1 import common_pb2, config_pb2, config_service_pb2, refs_pb2

from ..server.v1 import config as v1_config
from ..server.v1.common import ApiError
from ..server.v1.models import ConfigIn, ConfigOut
from .routes import Call
from .v1bits import checked, json_value, members, plain, stamp, value

Config = config_pb2.Config


def config_pb(c, q) -> tuple[config_pb2.Config, common_pb2.Linked]:
    """/v1's ConfigOut as a Config, with who changed it last."""
    ids, summaries = members(c, [q.updated_by])
    out = Config(version=q.version, values={k: json_value(v) for k, v in q.values.items()}, sources=q.from_,
                 groups=[Config.Group(name=g.name, devices=[refs_pb2.DeviceRef(name=d) for d in g.devices])
                         for g in q.groups],
                 layers=[Config.Layer(values={k: json_value(v) for k, v in layer.values.items()},
                                      **({"on": layer.on} if layer.on is not None else {}))
                         for layer in q.layers or []],
                 devices=[Config.Device(name=d.name, kind=value(Config.Device.Kind, d.kind)) for d in q.devices or []])
    if q.device is not None:
        out.device.name = q.device
    if q.updated_at:
        out.updated_at.CopyFrom(stamp(q.updated_at))
    if q.updated_by in ids:
        out.updated_by.CopyFrom(ids[q.updated_by])
    return out, common_pb2.Linked(members=summaries)


def GetConfig(req: config_service_pb2.GetConfigRequest, x: Call) -> config_service_pb2.GetConfigResponse:
    q = v1_config.get_config(p=x.p, c=x.c, on=req.on if req.HasField("on") else None, layers=req.layers)
    config, linked = config_pb(x.c, q)
    return config_service_pb2.GetConfigResponse(config=config, linked=linked)


async def UpdateConfig(req: config_service_pb2.UpdateConfigRequest, x: Call) -> config_service_pb2.UpdateConfigResponse:
    body = checked(ConfigIn, version=req.version, values={k: plain(v) for k, v in req.values.items()},
                   on=req.on if req.HasField("on") else None)
    try:
        q = await v1_config.put_config(body, x.request, p=x.p, c=x.c)
    except ApiError as e:
        if e.status == 409 and e.more and "current" in e.more:   # what it is now, as the type says it
            current, _ = config_pb(x.c, ConfigOut.model_validate(e.more["current"]))
            e.more = {"current": json_format.MessageToDict(current)}
        raise
    config, linked = config_pb(x.c, q)
    return config_service_pb2.UpdateConfigResponse(config=config, linked=linked)


IMPLS = {f"ConfigService.{fn.__name__}": fn for fn in (GetConfig, UpdateConfig)}
