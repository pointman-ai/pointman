"""Pointman's one OAuth client for a provider, shared by every hosted workspace through api.pointman.ai (MB-839, MB-840;
#extensions thread 32338: one Google client for every Pointman user). Its secret is only the cloud's
(cloud/google.py), as the GitHub App's is (github_app.py's shared App). A hosted core turns it on with MB_GOOGLE_SHARED;
a self-hosted one leaves it off, and its extensions use a client of their own, as before. Chosen by the deployment,
never tried after a failure.

- **The client:** its id (not a secret) and its one redirect URI, the cloud's callback, come from the cloud
  (`client`), for the node's sign-ins (/v1/node/oauth/{provider}/client).
- **Routing:** when a sign-in's provider link sends the browser to the cloud's callback, core registers its state's
  sha-256 there before anyone can open the go link (`register`, from sign_ins.took_state). The cloud then sends the
  browser on to this core's /oauth/callback, and the sign-in finishes as any redirect's does (MB-816, MB-820).
- **The broker:** a node's code exchange or refresh goes through here to the cloud (`token`), which adds the secret.
  Nothing passing through is kept or logged.
"""

from __future__ import annotations

import hashlib
import threading
import time
from urllib.parse import parse_qs, urlsplit

import httpx

from ..env import env
from . import settings

PROVIDERS = {"google": "GOOGLE_SHARED"}      # provider -> the setting that turns its shared client on
CLOUD_WAIT = 10                              # seconds core waits for api.pointman.ai
CLIENT_SECONDS = 3600                        # the client's id and redirect URI are asked again after this

_clients: dict[str, tuple[dict, float]] = {}
_lock = threading.Lock()


class SharedError(Exception):
    """`code` is the cloud's (or Google's, through it): `no_shared_client`, `invalid_grant`, `not_yours`,
    `upstream`…"""

    def __init__(self, status: int, code: str, message: str):
        super().__init__(message)
        self.status, self.code = status, code


def http() -> httpx.Client:
    """A client for api.pointman.ai (tests swap this for one with a stand-in transport)."""
    return httpx.Client(timeout=CLOUD_WAIT)


def shared(provider: str) -> bool:
    """Whether this core signs `provider`'s accounts in with Pointman's shared client."""
    return provider in PROVIDERS and settings.on(PROVIDERS[provider])


def _base() -> str:
    return (env("CLOUD_URL") or "https://api.pointman.ai").rstrip("/")


def callback(provider: str) -> str:
    """The shared client's redirect URI: the cloud's callback for `provider`."""
    return f"{_base()}/v1/oauth/{provider}/callback"


def _cloud(method: str, path: str, body: dict | None = None) -> dict:
    """One call to api.pointman.ai with this core's cloud token: its JSON answer, else SharedError with the cloud's
    code and words. The body is never logged."""
    token = env("CLOUD_TOKEN")
    if not token:
        raise SharedError(503, "no_shared_client", "this core has no token for api.pointman.ai (MB_CLOUD_TOKEN)")
    try:
        with http() as h:
            r = h.request(method, f"{_base()}{path}", json=body, timeout=CLOUD_WAIT,
                          headers={"Authorization": f"Bearer {token}", "Accept": "application/json"})
    except httpx.HTTPError as e:
        raise SharedError(502, "upstream", f"api.pointman.ai didn't answer ({type(e).__name__})") from None
    if r.status_code == 204:
        return {}
    try:
        d = r.json()
    except ValueError:
        d = None
    if r.status_code == 200 and isinstance(d, dict):
        return d
    err = d.get("error") if isinstance(d, dict) and isinstance(d.get("error"), dict) else {}
    code, why = str(err.get("code") or "upstream")[:40], str(err.get("message") or r.status_code)[:300]
    if r.status_code in (400, 403, 409, 429):
        raise SharedError(r.status_code, code, f"api.pointman.ai: {why}")
    if r.status_code == 404:
        raise SharedError(404, "no_shared_client", f"api.pointman.ai: {why}")
    raise SharedError(502, "upstream", f"api.pointman.ai: {why}")


def _on(provider: str) -> None:
    if not shared(provider):
        raise SharedError(404, "no_shared_client", f"this core has no shared {provider} client")


def client(provider: str) -> dict:
    """{provider, client_id, redirect_uri}: the shared client a node signs `provider`'s accounts in with, from the
    cloud (kept CLIENT_SECONDS). SharedError 404 `no_shared_client` when this core has none."""
    _on(provider)
    with _lock:
        got = _clients.get(provider)
    if got is not None and got[1] > time.monotonic():
        return got[0]
    d = _cloud("GET", f"/v1/oauth/{provider}/client")
    if not isinstance(d.get("client_id"), str) or d.get("redirect_uri") != callback(provider):
        raise SharedError(502, "upstream", f"api.pointman.ai's {provider} client isn't one this core can use")
    out = {"provider": provider, "client_id": d["client_id"], "redirect_uri": d["redirect_uri"]}
    with _lock:
        _clients[provider] = (out, time.monotonic() + CLIENT_SECONDS)
    return out


def provider_of(link: str | None) -> str | None:
    """The provider whose shared client a sign-in's provider link uses (its redirect_uri is the cloud's callback),
    when this core has it on; None for any other link, which needs nothing from the cloud."""
    if not isinstance(link, str):
        return None
    try:
        sent_to = parse_qs(urlsplit(link).query).get("redirect_uri") or []
    except ValueError:
        return None
    return next((p for p in PROVIDERS if shared(p) and callback(p) in sent_to), None)


def register(provider: str, state: str) -> None:
    """A sign-in through the shared client is starting: its state's sha-256 registered with the cloud, so the cloud
    sends the browser back here with it, once. SharedError when it isn't, and the sign-in can't come back."""
    _on(provider)
    _cloud("POST", f"/v1/oauth/{provider}/states", {"state_hash": hashlib.sha256(state.encode()).hexdigest()})


def token(provider: str, grant: dict) -> dict:
    """A node's code exchange or refresh, through the cloud, which adds the secret: the provider's answer as it is
    (access_token, expires_in, token_type, scope, and refresh_token and id_token on an exchange)."""
    _on(provider)
    return _cloud("POST", f"/v1/oauth/{provider}/token", grant)
