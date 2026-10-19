"""/v1 relays (PFE-33/34, thread 13661 [14107]): an app's iroh endpoint registers for our relays as it asks for their
list, for the device its token is (relays.py). A node's twin is `POST /v1/node/relays`. And the relays' own question:
may this endpoint relay (`POST /v1/relay/access`, iroh-relay's `access.http`)."""

from __future__ import annotations

import sqlite3

from fastapi import APIRouter, Depends, Request
from fastapi.responses import PlainTextResponse

from .. import relays
from .common import ApiError, Workspace, caller, conn, limited, workspace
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
    return RelaysOut(relays=relays.listed())


@router.post("/relay/access", response_class=PlainTextResponse, include_in_schema=False)
def relay_access(request: Request, c: sqlite3.Connection = Depends(conn)):
    """iroh-relay's access check (its `access.http`, PFE-32): `true` for an endpoint registered in the last week
    (`X-Iroh-NodeId`, the header iroh-relay 1.3.0 sends, though its docs say `X-Iroh-Endpoint-Id`), else `false`,
    which the relay takes as no. Only with the relays' token (`Authorization: Bearer`, RELAY_ACCESS_TOKEN): without
    it, 401, so nobody else can ask which endpoints are ours."""
    auth = request.headers.get("authorization", "")
    if not relays.token_ok(auth.removeprefix("Bearer ").strip() if auth.startswith("Bearer ") else None):
        limited(("relay-access", request.client.host if request.client else "?"), 1.0, 20, "relay access checks")
        raise ApiError(401, "unauthenticated", "a relay's access check, with the relays' token")
    endpoint = (request.headers.get("x-iroh-nodeid") or "").strip()
    return PlainTextResponse("true" if relays.allowed(c, endpoint) else "false")
