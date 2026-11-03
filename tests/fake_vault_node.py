"""A node's side of the vault for core's tests, now the Python node is gone (MB-355): the calls the Rust
node makes to core, with its token, for

- the vault's jobs (crates/pointman-vault/src/jobs.rs): `secret_read` seals what a path holds for the
  machines core names, `secret_save` opens this machine's seal, `secret_reseal` seals it for others;
- `pointman vault run` (node/src/cli/vault.rs): a use_secret ticket redeemed for this machine's seal;
- an MCP server's OAuth sign-in (node/src/extensions/mcp.rs): the state, the code once, the tokens sealed
  as the person's. `McpSignIn` stands in for the extension's part (pointman_mcp_remote) against
  tests/oauth_upstream.py.

Jobs are claimed as /api/requests/claim gives them, the same choice the stream makes when it sends a node
its commands. Seals are tests/sealing.py's (v1 for every machine, even one that says it opens age). Nothing
touches files: a path a job reads is looked up in `files`, and what a save opened is kept in `saved`, for
the test to check; the Rust node's own reads and writes are pointman-vault's, and tested there."""

import base64
import hashlib
import json
import secrets as tokens
import threading
from urllib.parse import urlencode

import httpx
from fastapi.testclient import TestClient

from tests import sealing

VAULT = ["secret_read", "secret_save", "secret_reseal"]
OAUTH = ["oauth_start", "oauth_code"]


class JobFailed(Exception):
    """A job the node turns down: its text goes back to core as the job's message."""


class Node:
    def __init__(self, app, token: dict, machine: str = "studio", *, opens=("v1",)):
        self.c = TestClient(app)                 # its own, so a Pump can use it from another thread
        self.lock = threading.Lock()             # one call at a time: a test's and its Pump's
        self.token, self.machine, self.opens = token, machine, list(opens)
        self.key = sealing.new_key()
        self.files: dict[str, str | bytes] = {}  # path -> what's there: KEY=value lines, or a file's bytes
        self.saved: dict[str, dict] = {}         # path -> the payload a secret_save opened
        self.mcp: McpSignIn | None = None

    @property
    def public(self) -> str:
        return sealing.public_key(self.key)

    def call(self, method: str, path: str, **kw):
        with self.lock:
            return self.c.request(method, path, headers=self.token, **kw)

    def ask(self, method: str, path: str, **kw):
        r = self.call(method, path, **kw)
        if r.status_code >= 300:
            raise JobFailed(f"the board: {method} {path} -> {r.status_code}: {r.text[:300]}")
        return r.json()

    def announce(self) -> dict:
        """This machine's key to core, as the node sends it when it starts."""
        return self.ask("PUT", "/v1/node/agent/machine-key", json={"machine": self.machine, "public_key": self.public,
                                                                   "opens": self.opens})

    def heartbeat(self, **info) -> None:
        self.ask("POST", "/v1/node/agent/heartbeat", json={"info": {"hostname": self.machine, **info}})

    def poll(self) -> int:
        """Does every queued job it takes for this machine; how many."""
        kinds, n = VAULT + (OAUTH if self.mcp else []), 0
        while req := self.ask("POST", "/v1/node/requests/claim", json={"kinds": kinds, "machine": self.machine}):
            p = req.get("params") or {}
            try:
                message, result = self.vault_job(req["kind"], p) if req["kind"] in VAULT else \
                    self.mcp.job(self, req["kind"], p)
                status = "done"
            except JobFailed as e:
                status, message, result = "failed", str(e), None
            self.ask("PATCH", f"/v1/node/requests/{req['id']}", json={"status": status, "message": message,
                                                                       "result": result})
            n += 1
        return n

    # ------------------------------------------------------------ the vault's jobs

    def vault_job(self, kind: str, p: dict) -> tuple[str, dict]:
        sid = p["secret_id"]
        if kind == "secret_read":
            payload, info = self.read(p["path"], p.get("keys") or [])
            keys = self.machine_keys(p.get("machines") or [self.machine])
            posted = self.ask("PUT", f"/api/agent/secrets/{sid}", json={"seals": seals(payload, keys, sid),
                                                                        "info": info})
            return f"Shared {info['name']}", {"message_id": posted.get("message_id")}
        payload = self.opened(sid)
        if kind == "secret_save":
            self.saved[p["path"]] = json.loads(payload)
            return f"Saved to {p['path']}", {"path": p["path"]}
        keys = self.machine_keys([m for m in p.get("machines") or [] if m != self.machine])
        if not keys:
            raise JobFailed("none of those machines is approved for secrets")
        kept = self.ask("PUT", f"/api/agent/secrets/{sid}/seals", json={"seals": seals(payload, keys, sid), "info": {}})
        return "Sealed for " + ", ".join(kept.get("machines") or []), {}

    def read(self, path: str, keys: list[str]) -> tuple[bytes, dict]:
        """What a path holds, as pointman-vault's read gives it: some of its variables, or the whole file."""
        if path not in self.files:
            raise JobFailed(f"{path} isn't a file")
        data, name = self.files[path], path.rsplit("/", 1)[-1]
        if not keys:
            raw = data.encode() if isinstance(data, str) else data
            return (json.dumps({"kind": "file", "name": name, "data": base64.b64encode(raw).decode()}).encode(),
                    {"kind": "file", "name": name, "bytes": len(raw)})
        found = dict(line.split("=", 1) for line in data.splitlines() if "=" in line)
        if missing := [k for k in keys if k not in found]:
            raise JobFailed(f"{name} doesn't set {', '.join(missing)}")
        return (json.dumps({"kind": "env", "vars": {k: found[k] for k in keys}}).encode(),
                {"kind": "env", "name": ", ".join(keys), "keys": keys})

    def machine_keys(self, machines: list[str]) -> dict[str, str]:
        got = self.ask("GET", "/api/agent/machine-keys", params={"machines": ",".join(machines), "formats": "true"})
        return {m: k["key"] for m, k in got.items()}

    def opened(self, sid: int) -> bytes:
        """This machine's seal of a secret, opened."""
        got = self.ask("GET", f"/api/agent/secrets/{sid}/seal", params={"machine": self.machine})
        return sealing.unseal(got["sealed"], self.key, sid)

    def redeem(self, ticket: str, command: str = "python") -> dict | None:
        """A use_secret ticket, as `pointman vault run TICKET -- python …` redeems it: the payload, or None
        when core says no."""
        r = self.call("POST", "/v1/node/agent/vault/redeem", json={"ticket": ticket, "machine": self.machine,
                                                                   "command": command})
        if r.status_code >= 300:
            return None
        got = r.json()
        return json.loads(sealing.unseal(got["sealed"], self.key, got["secret_id"]))


def seals(payload: bytes, keys: dict[str, str], sid: int) -> dict[str, str]:
    return {m: sealing.seal(payload, k, sid) for m, k in keys.items()}


class Pump:
    """Nodes doing their jobs in the background, as they would, so a tool call that waits for them
    finishes in one go. With heartbeats, each is online for core (there to reseal)."""

    def __init__(self, *nodes: Node, heartbeats: bool = True):
        self.nodes, self.heartbeats, self.stop = nodes, heartbeats, threading.Event()
        self.thread = threading.Thread(target=self.run, daemon=True)

    def run(self):
        while not self.stop.is_set():
            for n in self.nodes:
                if self.heartbeats:
                    n.heartbeat()
                n.poll()
            self.stop.wait(0.1)

    def __enter__(self):
        self.thread.start()
        return self

    def __exit__(self, *exc):
        self.stop.set()
        self.thread.join(timeout=5)


class McpSignIn:
    """An MCP extension's OAuth sign-in on a node, against tests/oauth_upstream.py: the extension's part
    (a registered client, PKCE, the token exchange) and the node's calls to core around it."""

    def __init__(self, extension: str, upstream, redirect_uri: str = "http://test/oauth/callback"):
        self.extension, self.up, self.redirect = extension, upstream, redirect_uri
        self.client_id: str | None = None
        self.verifiers: dict[str, str] = {}      # state -> PKCE verifier

    def job(self, node: Node, kind: str, p: dict) -> tuple[str, dict]:
        if p.get("extension") != self.extension:
            raise JobFailed(f"{node.machine} doesn't have {p.get('extension') or 'that extension'} on")
        if kind == "oauth_start":
            if not p.get("person"):
                raise JobFailed("who's signing in? (no person)")
            return f"Open the link to sign in to {self.extension}", {"url": self.start(node, p["person"],
                                                                                       p.get("started_by"))}
        got = node.ask("POST", "/v1/node/agent/oauth/code", json={"state": p["state"], "machine": node.machine})
        r = httpx.post(f"{self.up.base}/oauth/token", data={
            "grant_type": "authorization_code", "code": got["code"], "redirect_uri": self.redirect,
            "client_id": self.client_id, "code_verifier": self.verifiers.pop(p["state"])})
        if r.status_code != 200:
            raise JobFailed(f"{self.extension} turned the code down ({r.status_code})")
        self.save(node, p["person"], r.json(), state=p["state"])
        return f"Signed in to {self.extension} for @{p['person']}", {"person": p["person"]}

    def start(self, node: Node, person: str, started_by: str | None = None) -> str:
        """The sign-in link for a person, with core told its state (so the code comes back to this machine)."""
        if self.client_id is None:
            self.client_id = httpx.post(f"{self.up.base}/oauth/register", json={
                "redirect_uris": [self.redirect], "token_endpoint_auth_method": "none"}).json()["client_id"]
        state, verifier = tokens.token_urlsafe(24), tokens.token_urlsafe(48)
        self.verifiers[state] = verifier
        challenge = base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).rstrip(b"=").decode()
        page = f"{self.up.base}/oauth/authorize?" + urlencode({
            "response_type": "code", "client_id": self.client_id, "redirect_uri": self.redirect, "state": state,
            "code_challenge": challenge, "code_challenge_method": "S256"})
        # as the Rust node does (MB-820): core keeps the provider's link in memory, and people get core's go link
        node.ask("POST", "/v1/node/agent/oauth/states", json={"state": state, "extension": self.extension,
                                                              "person": person, "machine": node.machine,
                                                              "started_by": started_by, "url": page})
        server = self.redirect.removesuffix("/oauth/callback")
        return f"{server}/oauth/go/{hashlib.sha256(state.encode()).hexdigest()}"

    def save(self, node: Node, person: str, data: dict, state: str | None = None) -> None:
        """oauth.save: a new version of the person's tokens, sealed to this machine's key. A sign-in's carries its
        state, which makes this machine their refresher; without one, only the refresher may save."""
        got = node.ask("POST", "/v1/node/agent/oauth/tokens", json={"extension": self.extension, "person": person,
                                                                    "machine": node.machine, "state": state})
        key = (got["keys"].get(node.machine) or {}).get("key")
        if not key:
            raise JobFailed(f"{node.machine}'s key for secrets isn't approved yet")
        sealed = sealing.seal(json.dumps(data).encode(), key, got["secret_id"])
        node.ask("PUT", f"/v1/node/agent/secrets/{got['secret_id']}", json={
            "seals": {node.machine: sealed}, "info": {"kind": "oauth", "name": f"oauth.{self.extension}.{person}"}})

    def load(self, node: Node, person: str) -> dict | None:
        """oauth.load: the person's tokens from this machine's seal, or None when they haven't signed in here."""
        r = node.call("GET", "/v1/node/agent/oauth/tokens", params={"extension": self.extension, "person": person,
                                                                    "machine": node.machine})
        if r.status_code == 404:
            return None
        assert r.status_code == 200, r.text
        return json.loads(sealing.unseal(r.json()["sealed"], node.key, r.json()["secret_id"]))
