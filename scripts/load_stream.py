"""Load test of core's stream, all local: N simulated nodes (each its own node token and machine) on
/v1/stream. Measures call latency, job push latency, and core's CPU and memory, idle and while posts
arrive. Usage: uv run --with websockets --with psutil python load_stream.py 50 200 500"""
import asyncio
import json
import os
import secrets
import socket
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import httpx
import psutil
import websockets

from messageboard.server import db
from messageboard.server.admin import hash_token


def pct(xs, p):
    xs = sorted(xs)
    return xs[min(len(xs) - 1, int(len(xs) * p))]


async def run(n: int) -> dict:
    work = Path(tempfile.mkdtemp(prefix=f"mbload{n}-", dir="/tmp"))
    data = work / "core"
    data.mkdir()
    port = (lambda s: (s.bind(("127.0.0.1", 0)), s.getsockname()[1], s.close())[1])(socket.socket())
    base = f"http://127.0.0.1:{port}"
    env = {k: v for k, v in os.environ.items() if not k.startswith("MB_")}
    env.update(MB_STREAM="1", MB_STORAGE="local", MB_DATA=str(data))
    core = subprocess.Popen([sys.executable, "-c", f"""
import uvicorn
from messageboard.server.app import create_app
uvicorn.run(create_app(__import__('pathlib').Path({str(data)!r})), host='127.0.0.1', port={port}, log_level='error', ws_max_size=1<<20)
"""], env=env, stdout=subprocess.DEVNULL, stderr=open(work / "core.log", "w"))
    try:
        for _ in range(200):
            try:
                httpx.get(f"{base}/healthz", timeout=1)
                break
            except httpx.HTTPError:
                await asyncio.sleep(0.05)
        proc = psutil.Process(core.pid)
        conn = db.connect(data / "board.db")
        mid = db.ensure_member(conn, "mac", "Mac", "agent", None)
        hid = db.ensure_member(conn, "james", "James", "human", None)
        tokens = []
        for i in range(n):
            t = secrets.token_urlsafe(24)
            conn.execute("INSERT INTO tokens (name, role, token_hash, member_id, created_at) VALUES (?, 'daemon', ?, ?, ?)",
                         (f"node{i}", hash_token(t), mid, time.time()))
            tokens.append(t)
        jt = secrets.token_urlsafe(24)
        conn.execute("INSERT INTO tokens (name, role, token_hash, member_id, created_at) VALUES ('james', 'admin', ?, ?, ?)",
                     (hash_token(jt), hid, time.time()))
        conn.close()
        H = {"Authorization": f"Bearer {jt}"}
        url = base.replace("http", "ws") + "/v1/stream"

        got_command: dict[int, float] = {}
        nodes = []
        t0 = time.perf_counter()

        async def node(i):
            ws = await websockets.connect(url, additional_headers={"Authorization": f"Bearer {tokens[i]}"},
                                          max_size=2 ** 22, ping_interval=20)
            await ws.send(json.dumps({"t": "hello", "protocol": 1, "node": f"n{i}", "machine": f"m{i}",
                                      "version": "load", "kinds": ["node_ping"]}))
            await ws.recv()
            pending = {}

            async def reader():
                async for raw in ws:
                    m = json.loads(raw)
                    if m["t"] == "reply" and m["id"] in pending:
                        pending.pop(m["id"]).set_result(m)
                    elif m["t"] == "command":
                        got_command[m["id"]] = time.perf_counter()
                        await ws.send(json.dumps({"t": "call", "id": f"done{m['id']}", "method": "PATCH",
                                                  "path": f"/api/requests/{m['id']}", "body": {"status": "done"}}))
            task = asyncio.create_task(reader())
            seq = 0

            async def call(path):
                nonlocal seq
                seq += 1
                fut = asyncio.get_running_loop().create_future()
                pending[seq] = fut
                t = time.perf_counter()
                await ws.send(json.dumps({"t": "call", "id": seq, "method": "GET", "path": path}))
                await fut
                return (time.perf_counter() - t) * 1000
            return ws, task, call

        for chunk in range(0, n, 50):
            nodes += await asyncio.gather(*(node(i) for i in range(chunk, min(n, chunk + 50))))
        connect_s = time.perf_counter() - t0
        await asyncio.sleep(2)
        rss = proc.memory_info().rss / 2 ** 20

        # idle: CPU over 5 s with every node connected and nothing happening
        proc.cpu_percent(None)
        await asyncio.sleep(5)
        idle_cpu = proc.cpu_percent(None)

        # calls: 20 nodes, 25 calls each, all at once
        sample = nodes[: min(20, n)]
        lat = []

        async def burst(call):
            for _ in range(25):
                lat.append(await call("/api/status"))
        await asyncio.gather(*(burst(c) for _, _, c in sample))

        # the same over HTTP keep-alive, for comparison: 20 clients, 25 calls each, all at once
        hlat = []
        async def hburst():
            async with httpx.AsyncClient(base_url=base, headers={"Authorization": f"Bearer {tokens[0]}"}) as h:
                for _ in range(25):
                    t = time.perf_counter()
                    await h.get("/api/status")
                    hlat.append((time.perf_counter() - t) * 1000)
        await asyncio.gather(*(hburst() for _ in range(min(20, n))))

        # jobs: 50 node_pings, one every 50 ms; time from created to some node having it
        http = httpx.AsyncClient(base_url=base, headers=H, timeout=30)
        created = {}
        for _ in range(50):
            r = await http.post("/v1/workspaces/ws_1/jobs", json={"job": {"kind": "node_ping"}})
            created[int(r.json()["job"]["id"].removeprefix("job_"))] = time.perf_counter()
            await asyncio.sleep(0.05)
        await asyncio.sleep(2)
        push = [(got_command[i] - t) * 1000 for i, t in created.items() if i in got_command]

        # posts arriving: 10 posts a second for 5 s (every one is a database change every node's wait sees)
        general = next(c["id"] for c in (await http.get("/api/channels")).json() if c.get("name") == "general")
        proc.cpu_percent(None)
        for k in range(50):
            await http.post(f"/api/channels/{general}/messages", json={"body": f"load {k}"})
            await asyncio.sleep(0.1)
        posts_cpu = proc.cpu_percent(None)
        await http.aclose()
        for ws, task, _ in nodes:
            task.cancel()
            await ws.close()
        return {"nodes": n, "connect_s": round(connect_s, 2), "rss_mb": round(rss), "idle_cpu_pct": idle_cpu,
                "call_p50_ms": round(statistics.median(lat), 1), "call_p99_ms": round(pct(lat, 0.99), 1),
                "http_p50_ms": round(statistics.median(hlat), 1), "http_p99_ms": round(pct(hlat, 0.99), 1),
                "push_p50_ms": round(statistics.median(push), 1) if push else None,
                "push_p99_ms": round(pct(push, 0.99), 1) if push else None, "jobs_delivered": f"{len(push)}/50",
                "posts_cpu_pct": posts_cpu}
    finally:
        core.terminate()
        core.wait(10)


async def main():
    for n in map(int, sys.argv[1:] or ["50"]):
        print(json.dumps(await run(n)), flush=True)

asyncio.run(main())
