"""relays_service.proto's RelayService (TYPES-5): an app's iroh endpoint registers for our relays as it asks for
their list, for the device its token is, over today's /v1 relays route (relays.py)."""

from __future__ import annotations

from pointman.v1 import relays_service_pb2 as rs

from ..server.v1 import relays as v1_relays
from ..server.v1.models import RelayIn
from .routes import Call


def RegisterRelays(req: rs.RegisterRelaysRequest, x: Call) -> rs.RegisterRelaysResponse:
    out = rs.RegisterRelaysResponse()
    for r in v1_relays.app_relays(RelayIn(endpoint_id=req.endpoint_id), w=x.w, p=x.p, c=x.c).relays:
        relay = out.relays.add(url=r.url)
        if r.quic_port is not None:
            relay.quic_port = r.quic_port
    return out


IMPLS = {"RelayService.RegisterRelays": RegisterRelays}
