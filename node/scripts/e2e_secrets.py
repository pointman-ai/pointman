"""pointman-node's vault jobs end to end against a real local core (scripts/local_core.py): secrets move
between sessions through Rust nodes, and no value shows anywhere.

Set up as tests/test_secrets.py's `board` fixture does: a channel whose first post, @james's, mentions
@scene and @editor, their sessions registered as runs (S0, S1), and two machines, each a Rust node with
its own token, key file and home folder:

- studio (`pointman-node run --machine studio`, secret kinds): its key goes to core, James approves it by
  its fingerprint. @scene shares OPENAI_API_KEY from ~/a/.env with share_secret, through `pointman-node mcp`;
  @editor saves it into ~/b with save_secret. The file matches; it's owner-only; Python's vault opens
  the seal the Rust node made.
- While studio takes the secret kinds, a Python-style `POST /api/requests/claim` for studio gets none
  of them (and does get one while studio doesn't take them).
- laptop (another node, approved late): @editor's save there first fails, then, once laptop is
  approved, core has studio reseal it for laptop and laptop saves it in its own home.

Then it looks for the value in every tool answer, post, request, log and database table.
Never touches the production core or any real token or key.

    cd node && cargo build --release
    PYTHONDONTWRITEBYTECODE=1 ../.venv/bin/python scripts/e2e_secrets.py
"""

from __future__ import annotations

import argparse
import base64
import itertools
import json
import os
import re
import shutil
import signal
import stat
import subprocess
import sys
import tempfile
from pathlib import Path

import httpx

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(HERE.parents[1] / "src"))
from e2e_local_core import NODE_DIR, Core, Relay, free_port, wait_until  # noqa: E402

KEY = "sk-live-0123456789abcdef"          # a made-up value, as in tests/test_secrets.py
SECRET_KINDS = ["secret_read", "secret_save", "secret_reseal"]
ALL_KINDS = ",".join(["node_ping", *SECRET_KINDS])


def line(text: str, field: str) -> str:
    """A field's value in a typed tool's answer (typed/text.py's `field: value` lines), as tests/test_typed_mcp's."""
    found = re.search(rf"^ *{field}: (.*)$", text, re.M)
    assert found, (field, text)
    return found.group(1)


def new_channel(http: httpx.Client, auth: dict, name: str, words: str) -> tuple[str, int]:
    """A channel made with its first post (CreateChannel), as `auth`'s caller: its id (ch_N) and that post's number,
    which a run is opened for."""
    r = http.post("/v1/workspaces/ws_1/channels", headers=auth,
                  json={"name": name, "blocks": [{"text": {"markdown": words}}]})
    assert r.status_code == 201, r.text
    channel = r.json()["channel"]
    return channel["id"], int(channel["lastPost"]["id"].removeprefix("post_"))


class Node:
    def __init__(self, binary: Path, scratch: Path, url: str, token_file: str, name: str, machine: str):
        self.home = scratch / f"home-{machine}"
        self.home.mkdir(parents=True, exist_ok=True)
        self.sock = scratch / f"{machine}.sock"
        self.key_file = scratch / f"{machine}-state" / "secret.key"
        self.log = scratch / f"{machine}.log"
        self.machine, self.name, self.binary = machine, name, binary
        env = {k: v for k, v in os.environ.items() if not k.startswith(("MB_", "DAILIES_", "CLAUDE"))}
        env.update(HOME=str(self.home), MB_NODE_LOG="info")
        self.proc = subprocess.Popen(
            [str(binary), "run", "--server", url, "--token-file", token_file, "--name", name, "--machine", machine,
             "--kinds", ALL_KINDS, "--socket", str(self.sock), "--key-file", str(self.key_file)],
            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=open(self.log, "w"), env=env)

    def fingerprint(self) -> str:
        def found():
            for line in self.log.read_text().splitlines():
                if "secrets: this machine's key " in line and " (from " in line:
                    return line.split("secrets: this machine's key ")[1].split()[0]
            return None
        return wait_until(found, 10, f"{self.machine}'s fingerprint in its log")

    def update(self, kinds: str) -> str:
        return subprocess.run([str(self.binary), "update", "--kinds", kinds, "--socket", str(self.sock)],
                              capture_output=True, text=True, check=True).stdout

    def stop(self):
        if self.proc.poll() is None:
            self.proc.send_signal(signal.SIGTERM)
            self.proc.wait(5)


class Session:
    """A Claude Code session's MCP server: `pointman-node mcp` on a node's socket, as that session."""

    ids = itertools.count(100)

    def __init__(self, binary: Path, node: Node, token: str, session: str, stderr_file: Path):
        env = {k: v for k, v in os.environ.items() if not k.startswith(("MB_", "CLAUDE"))}
        env.update(MB_TOKEN=token, MB_SESSION=session, MB_MACHINE=node.machine,
                   MB_CACHE=str(stderr_file.parent / "cache"))   # never the real cache mb mcp shares
        self.relay = Relay([str(binary), "mcp", "--socket", str(node.sock)], env, stderr=open(stderr_file, "a"))
        self.relay.send({"jsonrpc": "2.0", "id": 1, "method": "initialize",
                         "params": {"protocolVersion": "2025-06-18", "capabilities": {},
                                    "clientInfo": {"name": "e2e-secrets", "version": "0"}}})
        assert "result" in self.relay.recv()
        self.relay.send({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def tool(self, name: str, **args) -> tuple[str, bool]:
        rid = next(self.ids)
        self.relay.send({"jsonrpc": "2.0", "id": rid, "method": "tools/call", "params": {"name": name, "arguments": args}})
        out = self.relay.recv()
        assert out.get("id") == rid, out
        if "error" in out:
            return json.dumps(out["error"]), True
        result = out["result"]
        return "\n".join(c.get("text", "") for c in result["content"]), bool(result.get("isError"))

    def close(self):
        self.relay.close()


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", default=str(NODE_DIR / "target/release/pointman"))
    ap.add_argument("--keep", action="store_true")
    a = ap.parse_args()
    binary = Path(a.bin)
    scratch = Path(tempfile.mkdtemp(prefix="mbs-")).resolve()
    core = Core(scratch / "core", free_port(), scratch / "core.log",
                tokens=["mac:daemon:agent", "mac2:daemon:agent", "scene:member:agent", "editor:member:agent",
                        "james:member:human"])
    nodes: list[Node] = []
    sessions: list[Session] = []
    said: list[str] = []                                  # every tool answer, to look for the value in
    try:
        info = core.start()
        url, files = info["server"], info["tokens"]
        tok = {k: Path(v).read_text().strip() for k, v in files.items()}
        auth = {k: {"Authorization": f"Bearer {v}"} for k, v in tok.items()}
        james, mac = auth["james"], auth["mac"]
        http = httpx.Client(base_url=url, timeout=30)

        channel, first = new_channel(http, james, "Keys", "@scene @editor")
        for n, h in enumerate(("scene", "editor")):
            core.open_run(h, first, f"S{n}")

        # ---- studio: its key goes to core, and James approves it by the fingerprint it logs
        studio = Node(binary, scratch, url, files["mac"], "studio-rs", "studio")
        nodes.append(studio)
        fp = studio.fingerprint()
        machines = wait_until(lambda: {m["name"]: m for m in http.get("/v1/workspaces/ws_1/machines", headers=james).json()["machines"]}
                              .get("studio"), 10, "studio's key in core")
        assert machines["fingerprint"] == fp and machines["state"] == "STATE_PENDING", machines
        r = http.post("/v1/workspaces/ws_1/machines:approve", headers=james,
                      json={"machine": {"name": "studio"}, "fingerprint": fp})
        assert r.status_code == 200 and r.json()["machine"]["state"] == "STATE_APPROVED", r.text
        assert "is waiting for approval" in studio.log.read_text()
        print(f"ok  studio's key {fp} sent by the Rust node (PUT /v1/node/agent/machine-key, opens v1+age), approved by James")

        # ---- share on studio, save on studio
        (studio.home / "a").mkdir()
        (studio.home / "a" / ".env").write_text(f"# keys\nOPENAI_API_KEY={KEY}\nOTHER=1\n")
        (studio.home / "b").mkdir()
        (studio.home / "b" / ".env").write_text("EXISTING=1\n")
        scene = Session(binary, studio, tok["scene"], "S0", scratch / "relays.log")
        editor = Session(binary, studio, tok["editor"], "S1", scratch / "relays.log")
        sessions += [scene, editor]
        text, err = scene.tool("share_secret", path="~/a/.env", keys=["OPENAI_API_KEY"], to=["editor"],
                               channel=channel, text="For the TTS test", wait="15s")
        said.append(text)
        assert not err and line(text, "share") == "sec_1" and line(text, "post").startswith("post_"), text
        print(f"ok  @scene share_secret through pointman-node mcp: share {line(text, 'share')}, {line(text, 'post')}")
        text, err = editor.tool("save_secret", share="sec_1", path="~/b", wait="15s")
        said.append(text)
        assert not err and line(text, "saved").startswith(
            f"Saved to {studio.home / 'b' / '.env'} (owner-only): added OPENAI_API_KEY"), text
        saved = studio.home / "b" / ".env"
        assert saved.read_text() == f"EXISTING=1\nOPENAI_API_KEY={KEY}\n"
        assert stat.S_IMODE(saved.stat().st_mode) == 0o600
        print(f"ok  @editor save_secret on studio: {text!r}; the file matches, mode 600")

        # the seal the Rust node made is age (the Python node's seals still open: pointman-vault's python_vectors)
        db = core.db()       # core is Postgres only (thread 1808)
        sealed = dict(db.execute("SELECT machine, sealed FROM secret_seals WHERE secret_id = 1").fetchall())
        assert base64.b64decode(sealed["studio"]).startswith(b"age-encryption.org/v1\n")
        print("ok  the seal the Rust node made is age")

        # ---- claims: while studio takes the secret kinds, the Python node's claim gets none
        studio.update("node_ping")
        wait_until(lambda: [n for n in http.get("/v1/workspaces/ws_1/nodes", headers=james).json()["nodes"]
                            if n["name"] == "studio-rs" and n["kinds"] == ["node_ping"]], 5, "studio to drop them")
        text, err = scene.tool("share_secret", path="~/a/.env", keys=["OPENAI_API_KEY"], to=["editor"],
                               channel=channel, wait="0")
        said.append(text)
        assert not err, text
        queued = wait_until(lambda: [r for r in http.get("/api/requests", params={"status": "queued"},
                                                         headers=james).json() if r["kind"] == "secret_read"],
                            5, "the share to be queued")[0]
        claim = {"kinds": SECRET_KINDS, "machine": "studio"}
        got = http.post("/api/requests/claim", headers=mac, json=claim).json()
        assert got and got["id"] == queued["id"], got                      # not taken over: Python's to claim
        assert http.patch(f"/api/requests/{got['id']}", headers=mac,
                          json={"status": "queued", "message": "handed back"}).status_code == 200
        studio.update(ALL_KINDS)
        assert http.post("/api/requests/claim", headers=mac, json=claim).json() is None
        r = wait_until(lambda: [x for x in http.get("/api/requests", headers=james).json()
                                if x["id"] == queued["id"] and x["status"] == "done"], 10, "studio to do it")[0]
        assert http.post("/api/requests/claim", headers=mac, json=claim).json() is None
        print(f"ok  claims: without the secret kinds, Python's claim for studio got request {got['id']}; once "
              f"studio took them again, claim got none and studio did it ({r['message']!r})")

        # ---- laptop, approved late: studio reseals for it, laptop saves into its own home
        laptop = Node(binary, scratch, url, files["mac2"], "laptop-rs", "laptop")
        nodes.append(laptop)
        lfp = laptop.fingerprint()
        wait_until(lambda: {m["name"]: m for m in http.get("/v1/workspaces/ws_1/machines", headers=james).json()["machines"]}.get("laptop"),
                   10, "laptop's key in core")
        (laptop.home / "b").mkdir()
        editor_laptop = Session(binary, laptop, tok["editor"], "S1", scratch / "relays.log")
        sessions.append(editor_laptop)
        text, err = editor_laptop.tool("save_secret", share="sec_1", path="~/b", wait="15s")
        said.append(text)
        assert err and "laptop isn't approved" in text, text
        r = http.post("/v1/workspaces/ws_1/machines:approve", headers=james,
                      json={"machine": {"name": "laptop"}, "fingerprint": lfp})
        assert r.status_code == 200, r.text
        text, err = editor_laptop.tool("save_secret", share="sec_1", path="~/b", wait="15s")
        said.append(text)
        if err and "aren't online to seal it" in text:
            # core's vault.online() counts a machine as online only by the Python node's heartbeat
            # (agents.info.hostname), never by a node on the stream: a gap in core, reported. Here the
            # Python node that runs beside the Rust one on studio would be heartbeating, so stand in for it.
            print("note: core found no machine online to reseal (no heartbeat from a stream node); "
                  "sending studio's Python-node heartbeat as it would be running alongside")
            assert http.post("/api/agent/heartbeat", headers=mac, json={"info": {"hostname": "studio"}}).status_code == 200
            text, err = editor_laptop.tool("save_secret", share="sec_1", path="~/b", wait="15s")
            said.append(text)
        assert not err, text
        assert (laptop.home / "b" / ".env").read_text() == f"OPENAI_API_KEY={KEY}\n"
        resealed = [x for x in http.get("/api/requests", headers=james).json() if x["kind"] == "secret_reseal"]
        assert resealed and resealed[0]["status"] == "done" and resealed[0]["message"] == "Sealed for laptop", resealed
        assert "(secret_reseal) done" in studio.log.read_text() and "(secret_save) done" in laptop.log.read_text()
        print(f"ok  laptop approved late: studio resealed ({resealed[0]['message']!r}), laptop saved: {text!r}")

        # ---- the value is nowhere
        posts = http.get("/v1/workspaces/ws_1/posts", params={"channel": channel}, headers=james).json()
        requests_ = http.get("/api/requests", params={"limit": 500}, headers=james).json()
        for r in requests_:
            assert r["status"] in ("done", "failed"), r
            if r["status"] == "done":
                assert r["progress"] == 100, r
        stored = "".join(str(row) for t in ("secrets", "secret_seals", "requests", "messages")
                         for row in db.execute(f"SELECT * FROM {t}").fetchall())
        private = {n.machine: n.key_file.read_text().strip() for n in nodes}
        places = {"tool answers": "\n".join(said), "posts": json.dumps(posts), "requests": json.dumps(requests_),
                  "studio's log": studio.log.read_text(), "laptop's log": laptop.log.read_text(),
                  "the relays' logs": (scratch / "relays.log").read_text(), "core's log": core.log.read_text(),
                  "core's database": stored}
        for where, text in places.items():
            assert KEY not in text and KEY.encode().hex() not in text, f"the value is in {where}"
            for machine, k in private.items():
                assert k not in text, f"{machine}'s private key is in {where}"
        for n in nodes:
            assert stat.S_IMODE(n.key_file.stat().st_mode) == 0o600
        print(f"ok  the value is in none of: {', '.join(places)}; no private key either; key files are 600")
        print(f"    requests: {[(r['id'], r['kind'], r['status']) for r in sorted(requests_, key=lambda r: r['id'])]}")
    finally:
        for s in sessions:
            try:
                s.close()
            except Exception:  # noqa: BLE001
                pass
        for n in nodes:
            n.stop()
        core.stop()
        if a.keep:
            print("kept", scratch)
        else:
            shutil.rmtree(scratch, ignore_errors=True)


if __name__ == "__main__":
    main()
