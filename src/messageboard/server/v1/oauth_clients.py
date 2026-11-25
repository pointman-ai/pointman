"""Pointman's shared OAuth clients, for a workspace's nodes (MB-840; oauth_shared.py): the client a node's extensions
sign a provider's accounts in with, and their code exchanges and refreshes, which go on to api.pointman.ai. The
SDK's host calls (MB-841) reach these through the node. Each token asked for is audited, never a code or token."""

from __future__ import annotations

import sqlite3

from fastapi import APIRouter, Depends
from pydantic import BaseModel, Field

from .. import audit, node_binding, oauth_shared
from .. import db as core_db
from .common import ApiError, caller, conn

router = APIRouter()


class OauthGrantIn(BaseModel):
    grant: str = Field(pattern="^(code|refresh)$", description="`code` exchanges a code, `refresh` refreshes a token")
    code: str | None = Field(None, min_length=1, max_length=4096, description="the code the sign-in came back with")
    verifier: str | None = Field(None, pattern=r"^[A-Za-z0-9._~-]{43,128}$", description="its PKCE verifier")
    redirect_uri: str | None = Field(None, max_length=200, description="the shared client's, as the sign-in used")
    refresh_token: str | None = Field(None, min_length=1, max_length=4096)


def _node(p=Depends(caller)):
    if not node_binding.is_node(p):
        raise ApiError(403, "forbidden", "this is a node's, with its node's token")
    return p


def _failed(e: oauth_shared.SharedError) -> ApiError:
    return ApiError(e.status if e.status in (400, 403, 404, 409, 429, 503) else 502, e.code, str(e))


@router.get("/node/oauth/{provider}/client", include_in_schema=False)
def node_oauth_client(provider: str, p=Depends(_node)) -> dict:
    """{provider, client_id, redirect_uri}: the shared client this core signs `provider`'s accounts in with. 404
    `no_shared_client` when it has none (a self-hosted core, or MB_GOOGLE_SHARED off): the node's sign-ins then send
    core's own /oauth/callback, as before."""
    try:
        return oauth_shared.client(provider)
    except oauth_shared.SharedError as e:
        raise _failed(e) from None


@router.post("/node/oauth/{provider}/token", include_in_schema=False)
def node_oauth_token(provider: str, body: OauthGrantIn, p=Depends(_node),
                     c: sqlite3.Connection = Depends(conn)) -> dict:
    """A code exchanged or a token refreshed with the shared client, through api.pointman.ai: the provider's answer as
    it is. 400 with the provider's own `code` (`invalid_grant`: sign in again), 403 `not_yours` for a code or refresh
    token another workspace was given, 404 `no_shared_client`, 502 `upstream`."""
    grant = body.model_dump(exclude_none=True)
    ws = audit.workspace_of(c, p.member_id)
    try:
        got = oauth_shared.token(provider, grant)
    except oauth_shared.SharedError as e:
        raise _failed(e) from None
    with core_db.transaction(c):
        audit.by(c, p, "oauth.token", provider, {"grant": body.grant,
                                                 "machine": node_binding.machine_of(c, p.token_id)}, ws)
    return got
