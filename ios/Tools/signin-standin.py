#!/usr/bin/env python3
"""A stand-in for Sign in with Pointman's servers, until staging has them (thread 9927): AuthKit's page and code
exchange, api.pointman.ai, and each workspace's core grant, in front of a real local core so the apps end up
signed in to something. For screenshots and trying the flow on a simulator; the unit tests have their own, in
memory (ios/MessageBoardTests/SignInTests.swift). Nothing here is real: any email signs in, and every workspace's
core is the one --core points at, with the --core-token you give.

    python3 ios/Tools/signin-standin.py --port 8931 --core http://127.0.0.1:8932 --core-token-file token.txt \\
        --workspaces james,example,lab:creating

then run the app with
    -MBAuthClientID client_standin -MBAuthURL http://127.0.0.1:8931 -MBAccountsURL http://127.0.0.1:8931

Each workspace's core is http://localhost:<port + 10 + n>, a port of its own (the apps' ATS takes plain HTTP only
to local names, and *.localhost isn't one).
--workspaces "" with --can-create, --full or neither (an unverified email) shows the in-no-workspace answers, --expire-grants N makes
the first N grants run out before the core sees them, --core-delay S holds each core's answer to a grant for S
seconds (to see Joining…), and --auto-continue S has the sign-in page go on by itself after S seconds (UI tests
can't tap inside the web sheet).
"""
import argparse
import base64
import hashlib
import html
import http.client
import itertools
import json
import secrets
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlencode, urlsplit

HOP = {"connection", "keep-alive", "proxy-authenticate", "proxy-authorization", "te", "trailers",
       "transfer-encoding", "upgrade", "host", "content-length"}


class State:
    def __init__(self, args):
        self.args = args
        self.lock = threading.Lock()
        self.codes = {}       # code -> challenge
        self.refreshes = set()
        self.accesses = set()
        self.grants = {}      # grant -> workspace name
        self.made = itertools.count(1)
        self.granted = 0
        self.workspaces = []
        for item in filter(None, args.workspaces.split(",")):
            name, _, state = item.partition(":")
            self.workspaces.append({"name": name, "url": f"http://localhost:{args.port + 10 + len(self.workspaces)}",
                                    "role": "owner" if not self.workspaces else "member", "state": state or "ready"})
        with open(args.core_token_file) as f:
            self.core_token = f.read().strip()


def challenge(verifier):
    return base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).rstrip(b"=").decode()


PAGE = """<!doctype html><meta name=viewport content="width=device-width,initial-scale=1">
<title>Sign in · stand-in</title>
<style>body{{font:17px -apple-system,system-ui;margin:0;display:grid;place-items:center;min-height:100vh;background:#f2f2f7;color:#0a0d14}}
main{{background:#fff;border-radius:14px;padding:28px 24px;width:min(340px,86vw);box-shadow:0 1px 3px #0002}}
h1{{font-size:22px;margin:0 0 6px}}p{{color:#666;margin:0 0 18px;font-size:15px}}
input{{width:100%;box-sizing:border-box;font:inherit;padding:11px 12px;border:1px solid #ccc;border-radius:9px;margin-bottom:12px}}
a.b{{display:block;text-align:center;background:#0a0d14;color:#fff;text-decoration:none;padding:12px;border-radius:9px;font-weight:600}}
small{{display:block;margin-top:16px;color:#999;font-size:12px;text-align:center}}</style>
<main><h1>Sign in to Pointman</h1><p>Continue with your email.</p>
<input value="{email}" aria-label="Email"><a class=b id=go href="{back}">Continue</a>
<small>AuthKit stand-in (ios/Tools/signin-standin.py): nothing here is real</small></main>{auto}"""


class Handler(BaseHTTPRequestHandler):
    state: State
    # the workspace whose core this listener stands for; None: AuthKit and api.pointman.ai
    ws: str | None = None
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        print(f"{self.headers.get('Host', '')} {fmt % args}", flush=True)

    def reply(self, status, body, kind="application/json"):
        data = body if isinstance(body, bytes) else (json.dumps(body) if kind == "application/json" else body).encode()
        self.send_response(status)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def fail(self, status, code):
        self.reply(status, {"error": {"code": code, "message": f"stand-in: {code}"}})

    def body(self):
        n = int(self.headers.get("Content-Length") or 0)
        raw = self.rfile.read(n) if n else b""
        return raw, (json.loads(raw) if raw and "json" in self.headers.get("Content-Type", "") else {})

    def do_GET(self):
        self.route("GET")

    def do_POST(self):
        self.route("POST")

    def do_PUT(self):
        self.route("PUT")

    def do_PATCH(self):
        self.route("PATCH")

    def do_DELETE(self):
        self.route("DELETE")

    def route(self, method):
        s = self.state
        url = urlsplit(self.path)
        if self.ws is not None:
            return self.core(method, self.ws, url)
        raw, body = self.body()
        if method == "GET" and url.path == "/user_management/authorize":
            q = {k: v[0] for k, v in parse_qs(url.query).items()}
            if q.get("code_challenge_method") != "S256" or not q.get("code_challenge"):
                return self.fail(400, "pkce_required")
            code = secrets.token_urlsafe(12)
            with s.lock:
                s.codes[code] = q["code_challenge"]
            back = f"{q['redirect_uri']}?{urlencode({'code': code, 'state': q.get('state', '')})}"
            auto = (f"<script>setTimeout(()=>location.href=document.getElementById('go').href,{int(s.args.auto_continue*1000)})</script>"
                    if s.args.auto_continue else "")
            return self.reply(200, PAGE.format(email=html.escape(s.args.email), back=html.escape(back), auto=auto),
                              "text/html; charset=utf-8")
        if method == "POST" and url.path == "/user_management/authenticate":
            kind = body.get("grant_type")
            with s.lock:
                if kind == "authorization_code":
                    want = s.codes.pop(body.get("code"), None)
                    if not want or challenge(body.get("code_verifier", "")) != want:
                        return self.reply(400, {"error": "invalid_grant", "error_description": "stand-in: code or verifier"})
                elif kind == "refresh_token":
                    if body.get("refresh_token") not in s.refreshes:
                        return self.reply(400, {"error": "invalid_grant", "error_description": "stand-in: refresh token"})
                    s.refreshes.discard(body["refresh_token"])
                else:
                    return self.fail(400, "unsupported_grant_type")
                access, refresh = f"at_{next(s.made)}", f"rt_{next(s.made)}"
                s.accesses.add(access)
                s.refreshes.add(refresh)
            first, _, last = s.args.name.partition(" ")
            return self.reply(200, {"access_token": access, "refresh_token": refresh,
                                    "user": {"id": "user_standin", "email": s.args.email, "first_name": first, "last_name": last}})
        bearer = (self.headers.get("Authorization") or "").removeprefix("Bearer ")
        if bearer not in s.accesses:
            return self.fail(401, "unauthorized")
        if method == "GET" and url.path == "/v1/me":
            return self.reply(200, {"user": {"id": "user_standin", "email": s.args.email, "name": s.args.name},
                                    "workspaces": s.workspaces, "can_create": s.args.can_create,
                                    "full": s.args.full})
        parts = url.path.strip("/").split("/")
        if method == "POST" and len(parts) == 4 and parts[:2] == ["v1", "workspaces"] and parts[3] == "grant":
            found = next((w for w in s.workspaces if w["name"] == parts[2]), None)
            if not found:
                return self.fail(404, "not_found")
            with s.lock:
                s.granted += 1
                grant = secrets.token_urlsafe(16)
                if s.granted > s.args.expire_grants:
                    s.grants[grant] = found["name"]
            return self.reply(200, {"grant": grant, "url": found["url"]})
        return self.fail(404, "not_found")

    def core(self, method, ws, url):
        """A workspace's core: the grant is answered here, the rest goes to the real local core."""
        s = self.state
        raw, body = self.body()
        if url.path == "/v1/auth/grant" and method == "POST":
            time.sleep(s.args.core_delay)
            with s.lock:
                name = s.grants.pop(body.get("grant"), None)
            if name != ws:
                return self.fail(401, "grant_expired")
            return self.reply(200, {"token": s.core_token, "member": {"id": "mem_1", "handle": "james"}, "workspace": "ws_1"})
        core = urlsplit(s.args.core)
        conn = http.client.HTTPConnection(core.hostname, core.port, timeout=90)
        headers = {k: v for k, v in self.headers.items() if k.lower() not in HOP}
        try:
            conn.request(method, self.path, body=raw or None, headers=headers)
            got = conn.getresponse()
            data = got.read()
        except OSError as e:
            return self.fail(502, f"core: {e}")
        self.send_response(got.status)
        for k, v in got.getheaders():
            if k.lower() not in HOP:
                self.send_header(k, v)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--port", type=int, default=8931)
    p.add_argument("--core", required=True, help="the local core every workspace stands for")
    p.add_argument("--core-token-file", required=True, help="a file with an app token on that core")
    p.add_argument("--workspaces", default="james", help="name[:creating],… (empty: in none)")
    p.add_argument("--can-create", action=argparse.BooleanOptionalAction, default=False)
    p.add_argument("--full", action=argparse.BooleanOptionalAction, default=False)
    p.add_argument("--expire-grants", type=int, default=0)
    p.add_argument("--core-delay", type=float, default=0)
    p.add_argument("--auto-continue", type=float, default=0)
    p.add_argument("--email", default="james@example.com")
    p.add_argument("--name", default="James Briggs")
    args = p.parse_args()
    Handler.state = State(args)
    for w in Handler.state.workspaces:
        port = int(w["url"].rsplit(":", 1)[1])
        core = ThreadingHTTPServer(("127.0.0.1", port), type(f"Core_{w['name']}", (Handler,), {"ws": w["name"]}))
        threading.Thread(target=core.serve_forever, daemon=True).start()
    server = ThreadingHTTPServer(("127.0.0.1", args.port), Handler)
    print(f"stand-in on http://127.0.0.1:{args.port}, workspaces {[(w['name'], w['url']) for w in Handler.state.workspaces]}",
          flush=True)
    server.serve_forever()


if __name__ == "__main__":
    main()
