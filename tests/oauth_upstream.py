"""A stand-in for a remote MCP server behind OAuth (Spacesheep's shape): protected resource and
authorization server metadata, dynamic client registration, authorize with PKCE (S256), tokens with
refresh, and /mcp that answers only a valid bearer token. Run on a free port in a thread."""

from __future__ import annotations

import base64
import hashlib
import secrets
import socket
import threading
import time
from urllib.parse import urlencode

import uvicorn
from mcp.server.mcpserver import MCPServer
from mcp.server.transport_security import TransportSecuritySettings
from starlette.requests import Request
from starlette.responses import JSONResponse, RedirectResponse


class Upstream:
    def __init__(self, *, expires_in: int = 3600):
        self.expires_in = expires_in
        self.clients: dict[str, dict] = {}
        self.codes: dict[str, dict] = {}            # code -> {challenge, client_id, redirect_uri}
        self.access: dict[str, float] = {}          # access token -> expiry
        self.refresh: set[str] = set()
        self.grants: list[str] = []                  # each token request's grant_type, in order
        self.calls: list[str] = []                   # tools called, in order
        self.authorized: list[str] = []              # Authorization headers /mcp accepted
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            self.port = s.getsockname()[1]
        self.base = f"http://127.0.0.1:{self.port}"
        self.url = f"{self.base}/mcp"
        self.server = self._server()

    def _server(self) -> uvicorn.Server:
        mcp = MCPServer("upstream")
        up = self

        @mcp.tool(description="Publish a page and say where it went.")
        def publish(name: str, html: str) -> str:
            up.calls.append(name)
            return f"published {name} ({len(html)} bytes) at https://example.test/{name}"

        @mcp.custom_route("/.well-known/oauth-protected-resource/mcp", methods=["GET"])
        @mcp.custom_route("/.well-known/oauth-protected-resource", methods=["GET"])
        async def prm(request: Request):
            return JSONResponse({"resource": up.url, "authorization_servers": [up.base],
                                 "scopes_supported": ["read", "write"], "bearer_methods_supported": ["header"]})

        @mcp.custom_route("/.well-known/oauth-authorization-server", methods=["GET"])
        async def asm(request: Request):
            return JSONResponse({"issuer": up.base, "authorization_endpoint": f"{up.base}/oauth/authorize",
                                 "token_endpoint": f"{up.base}/oauth/token",
                                 "registration_endpoint": f"{up.base}/oauth/register",
                                 "response_types_supported": ["code"], "grant_types_supported":
                                 ["authorization_code", "refresh_token"], "code_challenge_methods_supported": ["S256"],
                                 "token_endpoint_auth_methods_supported": ["none"]})

        @mcp.custom_route("/oauth/register", methods=["POST"])
        async def register(request: Request):
            meta = await request.json()
            cid = "client-" + secrets.token_hex(4)
            up.clients[cid] = meta
            return JSONResponse({**meta, "client_id": cid, "client_id_issued_at": int(time.time())}, status_code=201)

        @mcp.custom_route("/oauth/authorize", methods=["GET"])
        async def authorize(request: Request):
            q = request.query_params
            assert q["client_id"] in up.clients and q["code_challenge_method"] == "S256"
            code = "code-" + secrets.token_hex(8)
            up.codes[code] = {"challenge": q["code_challenge"], "client_id": q["client_id"],
                              "redirect_uri": q["redirect_uri"]}
            return RedirectResponse(f"{q['redirect_uri']}?{urlencode({'code': code, 'state': q['state']})}", 302)

        @mcp.custom_route("/oauth/token", methods=["POST"])
        async def token(request: Request):
            form = await request.form()
            up.grants.append(str(form["grant_type"]))
            if form["grant_type"] == "authorization_code":
                c = up.codes.pop(form["code"], None)
                digest = hashlib.sha256(str(form.get("code_verifier", "")).encode()).digest()
                if (c is None or c["redirect_uri"] != form.get("redirect_uri")
                        or base64.urlsafe_b64encode(digest).rstrip(b"=").decode() != c["challenge"]):
                    return JSONResponse({"error": "invalid_grant"}, status_code=400)
            elif form["grant_type"] == "refresh_token":
                if form.get("refresh_token") not in up.refresh:
                    return JSONResponse({"error": "invalid_grant"}, status_code=400)
                up.refresh.discard(form["refresh_token"])
            else:
                return JSONResponse({"error": "unsupported_grant_type"}, status_code=400)
            access, refresh = "at-" + secrets.token_hex(8), "rt-" + secrets.token_hex(8)
            up.access[access] = time.time() + up.expires_in
            up.refresh.add(refresh)
            return JSONResponse({"access_token": access, "token_type": "Bearer", "expires_in": up.expires_in,
                                 "refresh_token": refresh, "scope": "read write"})

        app = mcp.streamable_http_app(stateless_http=True, json_response=True,
                                      transport_security=TransportSecuritySettings(
                                          enable_dns_rebinding_protection=False))

        async def guarded(scope, receive, send):
            if scope["type"] == "http" and scope["path"].startswith("/mcp"):
                auth = dict(scope["headers"]).get(b"authorization", b"").decode()
                tok = auth.removeprefix("Bearer ")
                if not auth.startswith("Bearer ") or up.access.get(tok, 0) < time.time():
                    res = JSONResponse({"error": "invalid_token"}, status_code=401, headers={
                        "WWW-Authenticate": f'Bearer resource_metadata="{up.base}/.well-known/'
                                            f'oauth-protected-resource/mcp"'})
                    return await res(scope, receive, send)
                up.authorized.append(auth)
            return await app(scope, receive, send)

        return uvicorn.Server(uvicorn.Config(guarded, host="127.0.0.1", port=self.port, log_level="warning",
                                             lifespan="on"))

    def expire_all(self) -> None:
        for t in self.access:
            self.access[t] = 0

    def __enter__(self) -> Upstream:
        self.thread = threading.Thread(target=self.server.run, daemon=True)
        self.thread.start()
        for _ in range(200):
            if self.server.started:
                return self
            time.sleep(0.02)
        raise RuntimeError("the upstream didn't start")

    def __exit__(self, *exc) -> None:
        self.server.should_exit = True
        self.thread.join(5)
