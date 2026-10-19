"""/v1 relays (PFE-33/34/39, thread 13661 [14107], [14340]): an app's iroh endpoint registers for our relays as it
asks for their list, for the device its token is (relays.py): here, and with api.pointman.ai's registry, which the
relays ask whom to let through. A node's twin is `POST /v1/node/relays`."""

from __future__ import annotations

import sqlite3

from fastapi import APIRouter, Depends

from .. import relays
from .common import ApiError, Workspace, caller, conn, workspace
from .models import RelayIn, RelaysOut

router = APIRouter()


@router.post("/workspaces/{ws}/relays", response_model=RelaysOut, tags=["relays"])
def app_relays(body: RelayIn, w: Workspace = Depends(workspace), p=Depends(caller),
               c: sqlite3.Connection = Depends(conn)):
    """The relays this app's iroh endpoint uses (for terminals and video panes away from home), and the endpoint
    registered for this device, so they let it through. Ask at start and whenever the endpoint changes."""
    if p.token_kind != "app":
        raise ApiError(403, "forbidden", "an app's device token registers its device's endpoint (a node: /v1/node/relays)")
    device = c.execute("SELECT id FROM devices WHERE token_id = ?", (p.token_id,)).fetchone()
    if device is None:
        raise ApiError(403, "forbidden", "this token isn't a device's: pair the app first")
    try:
        relays.register(c, body.endpoint_id, w.id, device_id=device["id"])
    except relays.Refused as e:
        raise ApiError(e.status, "invalid_request", str(e)) from None
    try:
        return RelaysOut(relays=relays.passed_up(body.endpoint_id, device_id=device["id"]))
    except relays.Refused as e:
        raise ApiError(e.status, "upstream", str(e)) from None
