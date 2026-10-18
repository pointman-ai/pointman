"""pointman-node end to end against a real local core (scripts/local_core.py), and the numbers for its README.

Starts a throwaway core with the stream on, then `pointman-node run` against it, and checks: the node
connects and is listed in /api/nodes; a node_ping job queued by a person is done by the node; a
session's MCP calls go through `pointman-node mcp` -> socket -> stream -> core's /mcp and back; after a
core restart the node reconnects by itself. Then measures: latency through the socket (`pointman-node
bench`), the same calls over plain HTTP as today's `mb mcp` makes them, `pointman-node mcp` start-up (launch
to initialize answered) beside a Python relay built on mb mcp's own LocalMCP, and the node's
memory. Never touches the production core or any real token.

    cd message-board-stream/node && cargo build --release
    PYTHONDONTWRITEBYTECODE=1 ../.venv/bin/python scripts/e2e_local_core.py
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import signal
import socket
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import httpx

HERE = Path(__file__).resolve().parent
NODE_DIR = HERE.parent
REPO = NODE_DIR.parent


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def stats(ms: list[float]) -> dict:
    s = sorted(ms)
    at = lambda q: s[round((len(s) - 1) * q)]  # noqa: E731
    return {"n": len(s), "min": round(s[0], 2), "median": round(at(0.5), 2), "p90": round(at(0.9), 2),
            "max": round(s[-1], 2), "mean": round(statistics.fmean(s), 2)}


def wait_until(check, secs: float, what: str):
    deadline = time.monotonic() + secs
    while time.monotonic() < deadline:
        try:
            got = check()
            if got:
                return got
        except Exception:  # noqa: BLE001
            pass
        time.sleep(0.05)
    raise SystemExit(f"timed out waiting for {what}")


def rss_kb(pid: int) -> int:
    return int(subprocess.run(["ps", "-o", "rss=", "-p", str(pid)], capture_output=True, text=True).stdout.strip())


class Core:
    def __init__(self, data: Path, port: int, log: Path, tokens: list[str] = (), extensions: Path | None = None):
        self.data, self.port, self.log, self.tokens, self.extensions = data, port, log, list(tokens), extensions
        self.proc = None
        self.info = None

    def start(self) -> dict:
        env = {k: v for k, v in os.environ.items() if not k.startswith(("MB_", "DAILIES_"))}
        env["PYTHONDONTWRITEBYTECODE"] = "1"
        extra = [a for t in self.tokens for a in ("--token", t)] + (["--extensions", str(self.extensions)]
                                                                    if self.extensions else [])
        self.proc = subprocess.Popen([sys.executable, str(HERE / "local_core.py"), "--dir", str(self.data),
                                      "--port", str(self.port), "--log-level", "info", *extra], stdout=subprocess.PIPE,
                                     stderr=open(self.log, "a"), env=env, text=True)
        self.info = json.loads(self.proc.stdout.readline())
        wait_until(lambda: httpx.get(self.info["server"] + "/", timeout=1).status_code < 500, 20, "core to start")
        return self.info

    def db(self):
        """A connection to this core's database: its own Postgres in the data folder (db._embedded_url),
        left running for core to stop."""
        import pgserver
        import psycopg

        uri = pgserver.get_server(str(self.data / "postgres"), cleanup_mode=None).get_uri()
        return psycopg.connect(psycopg.conninfo.make_conninfo(uri, dbname="mb"), autocommit=True)

    def open_run(self, handle: str, message_id: int, session_id: str | None = None) -> int:
        """A run of the agent's for a post, as core's wake opens one (waking.create_run), so its session's
        board calls (X-MB-Session) are that agent's."""
        import pgserver
        import psycopg

        from messageboard.server import db, pg, waking

        uri = pgserver.get_server(str(self.data / "postgres"), cleanup_mode=None).get_uri()
        conn = pg.connect(psycopg.conninfo.make_conninfo(uri, dbname="mb"))
        try:
            with db.transaction(conn):
                member = conn.execute("SELECT id FROM members WHERE handle = ?", (handle,)).fetchone()[0]
                trigger = conn.execute("SELECT id, channel_id, thread_id FROM messages WHERE id = ?",
                                       (message_id,)).fetchone()
                return waking.create_run(conn, member, dict(trigger), session_id, None)
        finally:
            conn.close()

    def stop(self) -> None:
        if self.proc and self.proc.poll() is None:
            self.proc.send_signal(signal.SIGTERM)
            try:
                self.proc.wait(10)
            except subprocess.TimeoutExpired:
                self.proc.kill()


class Relay:
    """`pointman-node mcp` (or any stdio MCP server command), driven as Claude Code drives it."""

    def __init__(self, cmd: list[str], env: dict, stderr=None):
        self.t0 = time.perf_counter()
        self.p = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  stderr=stderr if stderr is not None else subprocess.DEVNULL,
                                  env=env, text=True, bufsize=1)

    def send(self, msg: dict) -> None:
        self.p.stdin.write(json.dumps(msg) + "\n")
        self.p.stdin.flush()

    def recv(self) -> dict:
        line = self.p.stdout.readline()
        if not line:
            raise SystemExit("the relay closed stdout")
        return json.loads(line)

    def close(self) -> None:
        self.p.stdin.close()
        self.p.wait(10)


INIT = {"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "e2e", "version": "0"}}}


def startup_times(cmd: list[str], env: dict, n: int) -> list[float]:
    out = []
    for _ in range(n):
        r = Relay(cmd, env)
        r.send(INIT)
        answer = r.recv()
        out.append((time.perf_counter() - r.t0) * 1000)
        assert "result" in answer, answer
        r.close()
    return out


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", default=str(NODE_DIR / "target/release/pointman"))
    ap.add_argument("--n", type=int, default=200, help="requests per latency run")
    ap.add_argument("--launches", type=int, default=20, help="launches per start-up run")
    ap.add_argument("--keep", action="store_true", help="keep the scratch dir")
    a = ap.parse_args()
    binary = Path(a.bin)
    if not binary.exists():
        raise SystemExit(f"no {binary}: cargo build --release first")

    scratch = Path(tempfile.mkdtemp(prefix="mbn-e2e-"))     # short: the socket path must fit in 104 bytes
    port = free_port()
    core = Core(scratch / "core", port, scratch / "core.log")
    node = None
    results: dict = {"binary_bytes": binary.stat().st_size}
    try:
        info = core.start()
        url = info["server"]
        tok = lambda k: Path(info[k]).read_text().strip()  # noqa: E731
        person = {"Authorization": f"Bearer {tok('person_token_file')}"}
        session_token = tok("session_token_file")
        sock = scratch / "node.sock"
        node_log = scratch / "node.log"
        t = time.perf_counter()
        node = subprocess.Popen([str(binary), "run", "--server", url, "--token-file", info["node_token_file"],
                                 "--name", "localnode", "--socket", str(sock), "--herdr-session", "pointman-node-e2e-off"],
                                stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=open(node_log, "w"))

        # 1. connected, and core lists it
        def listed():
            nodes = httpx.get(url + "/api/nodes", headers=person).json()
            return [n for n in nodes if n["node"] == "localnode" and n.get("via") == "stream"]
        n = wait_until(listed, 10, "the node in /api/nodes")[0]
        results["connect_ms"] = round((time.perf_counter() - t) * 1000, 1)
        assert n["kinds"] == ["node_ping"] and n["protocol"] == 1, n
        print("ok  node connected and listed:", json.dumps(n))
        time.sleep(2)
        results["node_rss_kb_connected_fresh"] = rss_kb(node.pid)
        print(f"    node RSS, connected, before any call: {results['node_rss_kb_connected_fresh'] / 1024:.1f} MB")

        # 2. a job: a person queues node_ping, the node does it
        t = time.perf_counter()
        rid = httpx.post(url + "/api/requests", headers=person, json={"kind": "node_ping", "params": {}}).json()["id"]

        def done():
            r = [x for x in httpx.get(url + "/api/requests", headers=person).json() if x["id"] == rid][0]
            return r if r["status"] in ("done", "failed") else None
        r = wait_until(done, 10, "node_ping to be done")
        results["node_ping_ms"] = round((time.perf_counter() - t) * 1000, 1)
        assert r["status"] == "done" and r["message"] == "pong from localnode", r
        assert r["result"]["node"] == "localnode", r
        print(f"ok  node_ping {rid} done: {r['message']!r} {r['result']}")

        # 2b. a cancel: a slow node_ping, cancelled by the person while it runs
        rid = httpx.post(url + "/api/requests", headers=person,
                         json={"kind": "node_ping", "params": {"delay_ms": 10000}}).json()["id"]

        def status_of(i):
            return [x for x in httpx.get(url + "/api/requests", headers=person).json() if x["id"] == i][0]
        wait_until(lambda: status_of(rid)["status"] == "running", 10, "the slow node_ping to be running")
        t = time.perf_counter()
        r = httpx.patch(f"{url}/api/requests/{rid}", headers=person, json={"status": "cancelled"})
        assert r.status_code == 200, r.text
        wait_until(lambda: f"command {rid} cancelled: stopped" in node_log.read_text(), 10, "the node to stop it")
        results["cancel_to_stopped_ms"] = round((time.perf_counter() - t) * 1000, 1)
        wait_until(lambda: (status_of(rid)["message"] or "").startswith("cancelled; stopped on"), 10, "the report")
        time.sleep(0.5)
        r = status_of(rid)
        assert r["status"] == "cancelled", r
        print(f"ok  node_ping {rid} cancelled while running: stopped {results['cancel_to_stopped_ms']} ms after the "
              f"cancel; status {r['status']!r}, message {r['message']!r}")

        # 2c. update: what the node takes changes without reconnecting
        out = subprocess.run([str(binary), "update", "--kinds", "node_ping,rescan", "--socket", str(sock)],
                             capture_output=True, text=True, check=True).stdout.strip()
        wait_until(lambda: listed()[0]["kinds"] == ["node_ping", "rescan"], 5, "core to see the new kinds")
        subprocess.run([str(binary), "update", "--kinds", "node_ping", "--socket", str(sock)], check=True,
                       capture_output=True)
        wait_until(lambda: listed()[0]["kinds"] == ["node_ping"], 5, "core to see the kinds back")
        assert node_log.read_text().count("connected to core") == 1, "updates must not reconnect"
        print(f"ok  update: {out!r}; /api/nodes showed [node_ping, rescan], then [node_ping], same connection")

        # 3. a session's MCP calls through `pointman-node mcp`
        env = {k: v for k, v in os.environ.items() if not k.startswith(("MB_", "CLAUDE"))}
        env.update({"MB_TOKEN": session_token, "MB_MACHINE": "localnode",
                    "MB_CACHE": str(scratch / "cache")})   # never the real cache mb mcp shares
        relay = Relay([str(binary), "mcp", "--socket", str(sock)], env)
        relay.send(INIT)
        init = relay.recv()
        assert init["id"] == 1 and init["result"]["protocolVersion"], init
        relay.send({"jsonrpc": "2.0", "method": "notifications/initialized"})
        relay.send({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}})
        tools = relay.recv()
        names = [t["name"] for t in tools["result"]["tools"]]
        assert "post_message" in names, names
        relay.send({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "whoami", "arguments": {}}})
        who = relay.recv()
        assert who["id"] == 3 and "result" in who, who
        text = json.dumps(who["result"])
        relay.close()
        print(f"ok  mcp relay: initialize ({init['result']['protocolVersion']}), tools/list ({len(names)} tools), "
              f"whoami -> {text[:120]}")

        # 4. latency through the socket (pointman-node bench), against plain HTTP as `mb mcp` sends it today
        def bench(method: str) -> dict:
            out = subprocess.run([str(binary), "bench", "--socket", str(sock), "--n", str(a.n), "--method", method],
                                 capture_output=True, text=True, env=env, check=True).stdout
            print("   ", out.strip().replace("\n", "\n    "))
            return {k: float(v) for k, v in re.findall(r"(min|median|p90|max|mean) ([0-9.]+) ms", out)}
        results["socket_tools_list_ms"] = bench("tools/list")
        results["socket_ping_ms"] = bench("ping")

        headers = {"Authorization": f"Bearer {session_token}", "Accept": "application/json, text/event-stream",
                   "Content-Type": "application/json", "MCP-Protocol-Version": "2025-06-18",
                   "X-MB-Node": tok("node_token_file"), "X-MB-Machine": "localnode"}

        def http_times(method: str, keepalive: bool) -> dict:
            out = []
            client = httpx.Client(base_url=url) if keepalive else None
            body = {"jsonrpc": "2.0", "id": 0, "method": method, "params": {}}
            for i in range(a.n + 1):
                body["id"] = i
                t = time.perf_counter()
                if keepalive:
                    resp = client.post("/mcp", headers=headers, json=body)
                else:
                    resp = httpx.post(url + "/mcp", headers=headers, json=body)
                took = (time.perf_counter() - t) * 1000
                assert resp.status_code == 200 and "result" in resp.json(), resp.text[:200]
                if i:
                    out.append(took)
            if client:
                client.close()
            return stats(out)
        results["http_tools_list_keepalive_ms"] = http_times("tools/list", True)
        results["http_tools_list_new_connection_ms"] = http_times("tools/list", False)
        print("    http tools/list (keep-alive, as mb mcp's httpx.Client):", results["http_tools_list_keepalive_ms"])
        print("    http tools/list (a new connection each):", results["http_tools_list_new_connection_ms"])

        # 5. start-up: launch to initialize answered
        results["mcp_startup_ms"] = stats(startup_times([str(binary), "mcp", "--socket", str(sock)], env, a.launches))
        print("    pointman-node mcp start-up:", results["mcp_startup_ms"])

        # 6. memory while connected
        time.sleep(1)
        results["node_rss_kb_after_bench"] = rss_kb(node.pid)
        print(f"    node RSS after the runs: {results['node_rss_kb_after_bench'] / 1024:.1f} MB")

        # 7. core restarts: the node reconnects by itself, and calls work again
        core.stop()
        t = time.perf_counter()
        core.start()
        wait_until(listed, 40, "the node to reconnect")
        results["reconnect_after_core_restart_ms"] = round((time.perf_counter() - t) * 1000, 1)
        relay = Relay([str(binary), "mcp", "--socket", str(sock)], env)
        relay.send({"jsonrpc": "2.0", "id": 9, "method": "tools/list", "params": {}})
        assert "result" in relay.recv()
        relay.close()
        print(f"ok  core restarted: node back on the stream {results['reconnect_after_core_restart_ms']} ms after "
              "core was started again (core start-up included)")
        time.sleep(3)
        results["node_rss_kb_idle"] = rss_kb(node.pid)
        print(f"    node RSS idle, connected: {results['node_rss_kb_idle'] / 1024:.1f} MB")

        log = node_log.read_text()
        for secret in (session_token, tok("node_token_file"), tok("person_token_file")):
            assert secret not in log, "a token is in the node's log"
        print("ok  no token in the node's log")
        print(json.dumps(results, indent=1))
    finally:
        if node and node.poll() is None:
            node.send_signal(signal.SIGTERM)
            node.wait(5)
        core.stop()
        if a.keep:
            print("kept", scratch)
        else:
            shutil.rmtree(scratch, ignore_errors=True)


if __name__ == "__main__":
    main()
