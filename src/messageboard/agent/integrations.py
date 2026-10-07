"""MCP servers through the node (extension.toml's [mcp]; Spacesheep): the Python node runs each such
extension in agent.toml's `extensions`, keeps each person's sign-in sealed in the vault, and lets
this machine's sessions use it over a local socket (`mb mcp --server spacesheep`), the way
boardsmith's Rust node will (docs/dev/extensions.md, "MCP servers through the node").

- **Who's calling:** a session sends its own board token once per connection; core says whose it is
  (`/v1/node/agent/oauth/person`). The extension only ever hears the person's handle, and a session
  never sees an OAuth token.
- **Signing in:** `oauth_start` (from the apps) or a session's sign-in tool asks the extension for
  a link and tells core its state; `oauth_code` brings the code back, once, from core's memory.
- **Tokens:** the extension's `oauth.load` and `oauth.save`, sealed to this machine's key in the
  vault, one item per person.

The socket speaks JSON, one object a line: first {"hello": {"token", "server"}}, then
{"id", "method", "params"} with methods tools/list, tools/call, status and sign_in.
"""

from __future__ import annotations

import hashlib
import json
import logging
import os
import socketserver
import threading
import time
from collections.abc import Callable
from functools import partial
from pathlib import Path

from ..extensions.host import ExtensionError, ExtensionHost, find
from ..extensions.manifest import load
from . import vault
from .client import ServerError
from .config import AgentConfig
from .docs_publish import KIND as DOCS, DocsError, DocsPublisher
from .extensions import runs_here

log = logging.getLogger(__name__)

WHO_SECONDS = 600            # how long a session's person is remembered
CALL_SECONDS = 660


class McpIntegrations:
    def __init__(self, cfg: AgentConfig, state_dir: Path, client, *, key: Callable[[], object | None],
                 socket_path: Path | None = None, env: dict[str, str] | None = None):
        self.cfg, self.client, self.key = cfg, client, key
        self.state_dir, self.env = Path(state_dir), env
        self.hosts: dict[str, ExtensionHost] = {}
        for ext_id in runs_here(cfg, state_dir):    # agent.toml's, and those added from the apps
            try:
                host = self._host(ext_id)
                if host is not None:
                    self.hosts[ext_id] = host
            except (ExtensionError, ValueError, OSError) as e:      # not installed, or a bad manifest
                log.warning("extension %s can't start: %s", ext_id, e)
        # the developer docs, published through Spacesheep on each push to main (docs_publish.py)
        self.docs = DocsPublisher(cfg.docs_repo, lambda: self.hosts.get("spacesheep"))
        self.socket_path = Path(socket_path or state_dir / "mcp.sock")
        self.redirect_uri = client.server.rstrip("/") + "/oauth/callback"
        self._who: dict[str, tuple[float, dict]] = {}
        self._server: socketserver.ThreadingUnixStreamServer | None = None

    # ------------------------------------------------------------ running

    def start(self) -> None:
        if not self.hosts:
            return
        for h in self.hosts.values():
            h.start()
        self.socket_path.parent.mkdir(parents=True, exist_ok=True)
        try:
            self.socket_path.unlink()
        except FileNotFoundError:
            pass
        owner = self

        class Handler(socketserver.StreamRequestHandler):
            def handle(self):
                owner._serve(self.rfile, self.wfile)

        old = os.umask(0o177)                    # only this user's sessions can connect
        try:
            self._server = socketserver.ThreadingUnixStreamServer(str(self.socket_path), Handler)
        finally:
            os.umask(old)
        self._server.daemon_threads = True
        threading.Thread(target=self._server.serve_forever, name="mcp-socket", daemon=True).start()
        log.info("MCP servers for sessions: %s on %s", ", ".join(self.hosts), self.socket_path)

    def stop(self) -> None:
        if self._server is not None:
            self._server.shutdown()
            self._server.server_close()
            self._server = None
        for h in self.hosts.values():
            h.stop()

    def _host(self, ext_id: str) -> ExtensionHost | None:
        root = find(Path(self.cfg.extensions_dir), ext_id)
        if load(root).mcp is None:
            return None
        return ExtensionHost(
            root, node=self.cfg.name, machine=self.cfg.name, state_dir=self.state_dir, env=self.env,
            methods={"oauth.load": partial(self._load, ext_id), "oauth.save": partial(self._save, ext_id)})

    def status(self) -> list[dict]:
        return [h.status() for h in self.hosts.values()]

    def restart(self, ext_id: str) -> None:
        """Stop it and start it again, from its newest installed version (node health's fix).
        Sessions connected through the socket get an error for calls in flight, then carry on."""
        old = self.hosts.pop(ext_id, None)
        if old is not None:
            old.stop()
        host = self._host(ext_id)
        if host is None:
            raise ExtensionError(f"{ext_id} isn't an MCP server's extension")
        self.hosts[ext_id] = host
        if self._server is None:                # the socket starts with the first one
            self.start()
        else:
            host.start()
        if not host.wait_ready(30):
            raise ExtensionError(f"{ext_id} didn't start again: {host.error or 'no answer'}")

    # ------------------------------------------------------------ who has signed in here

    def people(self, ext_id: str) -> list[str]:
        """The people whose sign-in this machine has used for an extension, so node health can ask
        whether each still works (a token that can't be refreshed any more needs a new sign-in)."""
        return sorted(self._people().get(ext_id, []))

    def _people(self) -> dict:
        try:
            return json.loads((self.state_dir / "integrations" / "people.json").read_text(encoding="utf-8"))
        except (OSError, ValueError):
            return {}

    def _seen(self, ext_id: str, person: str) -> None:
        known = self._people()
        if person in known.get(ext_id, []):
            return
        known[ext_id] = sorted({*known.get(ext_id, []), person})
        path = self.state_dir / "integrations" / "people.json"
        path.parent.mkdir(parents=True, exist_ok=True)
        tmp = path.with_suffix(".tmp")
        tmp.write_text(json.dumps(known), encoding="utf-8")
        tmp.replace(path)

    # ------------------------------------------------------------ requests from core

    def kinds(self) -> list[str]:
        if not self.hosts:
            return []
        return ["oauth_start", "oauth_code"] + ([DOCS] if self.docs.available() else [])

    def handle(self, req: dict, finish: Callable[..., None]) -> None:
        params = req.get("params") or {}
        if req["kind"] == DOCS:
            try:
                finish(req, "done", *self.docs.publish(params))
            except (DocsError, ExtensionError) as e:
                finish(req, "failed", f"publishing the docs: {e}")
            return
        ext_id = str(params.get("extension") or "")
        host = self.hosts.get(ext_id)
        if host is None:
            finish(req, "failed", f"{self.cfg.name} doesn't have {ext_id or 'that extension'} on")
            return
        name = host.manifest.extension.name
        try:
            if req["kind"] == "oauth_start":
                out = self.start_sign_in(ext_id, str(params["person"]), params.get("started_by"))
                if out.get("url"):
                    finish(req, "done", f"Open the link to sign in to {name}", {"url": out["url"]})
                else:
                    finish(req, "done", f"Already signed in to {name}", {"signed_in": True})
            else:
                got = self.client.oauth_code(str(params["state"]), self.cfg.name)
                out = host.call("oauth.callback", {"state": params["state"], "code": got["code"],
                                                   "iss": got.get("iss")}, timeout=120)
                finish(req, "done", f"Signed in to {name} for @{out.get('person')}",
                       {"person": out.get("person"), "tools": out.get("tools")})
        except (ExtensionError, ServerError, KeyError) as e:
            # never the code: the errors say what failed, and the code isn't in them
            finish(req, "failed", f"{name}: {e}")

    def start_sign_in(self, ext_id: str, person: str, started_by: str | None = None) -> dict:
        out = self.hosts[ext_id].call("oauth.start", {"person": person, "redirect_uri": self.redirect_uri},
                                      timeout=90)
        if out.get("url"):
            self.client.oauth_state(state=out["state"], extension=ext_id, person=person, machine=self.cfg.name,
                                    started_by=started_by)
        return out

    # ------------------------------------------------------------ the person's tokens, in the vault

    def _machine_key(self):
        key = self.key()
        if key is None:
            raise ExtensionError(f"{self.cfg.name}'s key for secrets isn't set up yet (approve it in "
                                 "Settings › Machines)")
        return key

    def _load(self, ext_id: str, p: dict) -> dict:
        key = self._machine_key()
        got = self.client.oauth_tokens(ext_id, str(p["person"]), self.cfg.name)
        if got is None:
            return {"data": None}
        self._seen(ext_id, str(p["person"]))
        return {"data": json.loads(vault.unseal(got["sealed"], key, got["secret_id"]))}

    def _save(self, ext_id: str, p: dict) -> dict:
        self._machine_key()
        person = str(p["person"])
        got = self.client.oauth_new_tokens(ext_id, person, self.cfg.name)
        sid, k = got["secret_id"], (got.get("keys") or {}).get(self.cfg.name)
        if not k:
            raise ExtensionError(f"{self.cfg.name}'s key for secrets isn't approved yet (Settings › Machines)")
        payload = json.dumps(p.get("data") or {}).encode()
        sealed = vault.seal(payload, k["key"], sid, age="age" in k["opens"])
        self.client.put_secret(sid, {self.cfg.name: sealed}, {"kind": "oauth", "name": f"oauth.{ext_id}.{person}"})
        self._seen(ext_id, person)
        return {}

    # ------------------------------------------------------------ sessions, over the socket

    def _whose(self, token: str) -> dict:
        h = hashlib.sha256(token.encode()).hexdigest()
        kept = self._who.get(h)
        if kept and time.monotonic() - kept[0] < WHO_SECONDS:
            return kept[1]
        who = self.client.oauth_person(token)
        self._who[h] = (time.monotonic(), who)
        return who

    def _serve(self, rfile, wfile) -> None:
        lock = threading.Lock()

        def send(obj: dict) -> None:
            with lock:
                try:
                    wfile.write((json.dumps(obj) + "\n").encode())
                    wfile.flush()
                except OSError:
                    pass

        hello = _read(rfile)
        if hello is None:
            return
        h = hello.get("hello") or {}
        host = self.hosts.get(str(h.get("server") or ""))
        try:
            if host is None:
                raise ExtensionError(f"{self.cfg.name} has no MCP server {h.get('server')!r} on "
                                     f"(it has: {', '.join(self.hosts) or 'none'})")
            who = self._whose(str(h.get("token") or ""))
            info = host.call("mcp.info", {}, timeout=10)
        except (ExtensionError, ServerError) as e:
            send({"error": str(e)})
            return
        send({"ok": True, "member": who["member"], "person": who["person"], "machine": self.cfg.name, **info})
        while (msg := _read(rfile)) is not None:
            threading.Thread(target=self._answer, args=(host, who, msg, send), daemon=True).start()

    def _answer(self, host: ExtensionHost, who: dict, msg: dict, send) -> None:
        method, p = msg.get("method"), msg.get("params") or {}
        person = who["person"]
        try:
            if method == "tools/list":
                result = host.call("mcp.list_tools", {"person": person, "fresh": bool(p.get("fresh"))}, timeout=120)
            elif method == "tools/call":
                result = host.call("mcp.call_tool", {"person": person, "name": p.get("name"),
                                                     "arguments": p.get("arguments") or {}}, timeout=CALL_SECONDS)
            elif method == "status":
                result = host.call("mcp.status", {"person": person}, timeout=60)
            elif method == "sign_in":
                result = self.start_sign_in(host.id, person, started_by=who["member"])
            else:
                raise ExtensionError(f"no method {method}")
            send({"id": msg.get("id"), "result": result})
        except (ExtensionError, ServerError) as e:
            send({"id": msg.get("id"), "error": str(e).removeprefix(f"{host.id}: ")})


def _read(rfile) -> dict | None:
    while True:
        line = rfile.readline()
        if not line:
            return None
        try:
            return json.loads(line)
        except ValueError:
            continue
