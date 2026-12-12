"""Deliveries (docs/dev/deliveries.md) end to end on one machine: a real local core (scripts/local_core.py) and three
Rust nodes, each with its own agent.toml, inbox and iroh key (XDG_CONFIG_HOME), on iroh's local mode (127.0.0.1, no
relay). `pointman push <file> --to …` on S, followed to the end by the command itself, then checked from core:

1. **Direct** (`--to @editor --into renders`, editor registered on D1): the file lands in D1's inbox byte for byte,
   the version's blob is held on D1 and S (blobs.held_on) and never stored, /media answers 404 saying where, and the
   post in editor's DM with S names @editor.
2. **By the board** (`--to d2`, a node with iroh off): D2's fetch fails, S uploads the file to core, D2 fetches it from
   core's link in ranges; the blob is stored, nothing's held, and /media serves it.

Never touches the production core or any real token.

    PYTHONDONTWRITEBYTECODE=1 ../.venv/bin/python scripts/e2e_deliveries.py [--bin target/release/pointman]
"""

from __future__ import annotations

import argparse
import hashlib
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import httpx

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from e2e_local_core import NODE_DIR, Core, free_port, wait_until  # noqa: E402

KINDS = "file.offer,file.fetch,file.upload"


def sha_of(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        while chunk := f.read(4 << 20):
            h.update(chunk)
    return h.hexdigest()


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", default=str(NODE_DIR / "target/release/pointman"))
    ap.add_argument("--size-mb", type=int, default=200)
    ap.add_argument("--keep", action="store_true", help="keep the scratch dir")
    a = ap.parse_args()
    binary = Path(a.bin).resolve()
    if not binary.exists():
        raise SystemExit(f"no {binary}: cargo build --release first")

    scratch = Path(tempfile.mkdtemp(prefix="mbd-e2e-"))     # short: the sockets' paths must fit in 104 bytes
    core = Core(scratch / "core", free_port(), scratch / "core.log",
                tokens=["s:daemon:agent", "d1:daemon:agent", "d2:daemon:agent", "editor:member:agent",
                        "james:admin:human"])
    procs: list[subprocess.Popen] = []
    try:
        info = core.start()
        url = info["server"]
        tok = lambda name: Path(info["tokens"][name]).read_text().strip()  # noqa: E731
        person = httpx.Client(base_url=url, headers={"Authorization": f"Bearer {tok('james')}"}, timeout=30)
        with core.db() as c:
            # editor lives on d1, as the registry would have it after a spawn there
            c.execute("""INSERT INTO agent_settings (member_id, workspace_id, machine, source, updated_at)
                         SELECT id, 1, 'd1', 'e2e', extract(epoch from now()) FROM members WHERE handle = 'editor'""")

        def node(name: str, iroh: str) -> tuple[Path, dict]:
            home = scratch / name
            (home / "root" / "renders").mkdir(parents=True)
            (home / "xdg").mkdir()
            cfg = home / "agent.toml"
            cfg.write_text(f'server = "{url}"\ntoken = "{tok(name)}"\nname = "{name}"\nroot = "{home / "root"}"\n'
                           f'[deliveries]\ninbox = "{home / "inbox"}"\n')
            env = {k: v for k, v in os.environ.items() if not k.startswith(("MB_", "POINTMAN_"))}
            env.update(XDG_CONFIG_HOME=str(home / "xdg"), POINTMAN_AGENT_CONFIG=str(cfg), MB_NODE_LOG="info")
            procs.append(subprocess.Popen([str(binary), "run", "--config", str(cfg), "--name", name, "--kinds", KINDS,
                                           "--iroh", iroh, "--socket", str(home / "node.sock")],
                                          stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                          stderr=open(home / "node.log", "w"), env=env))

            def listed():
                nodes = person.get("/v1/workspaces/ws_1/nodes").json()["nodes"]
                return [n for n in nodes if n["name"] == name and n.get("via") == "VIA_STREAM" and "file.fetch" in n["kinds"]]
            wait_until(listed, 20, f"node {name} on the stream")
            return home, env

        s, s_env = node("s", "127.0.0.1:0")
        d1, _ = node("d1", "127.0.0.1:0")
        d2, _ = node("d2", "off")
        print("ok  core and three nodes up (s, d1, d2 with iroh off)")

        src = s / "root" / "renders" / "C0028 window.mov"
        with open(src, "wb") as f:
            for _ in range(a.size_mb):
                f.write(os.urandom(1 << 20))
        want = sha_of(src)
        size = src.stat().st_size

        def push(*args: str) -> tuple[str, float]:
            t = time.perf_counter()
            r = subprocess.run([str(binary), "push", str(src), *args], env=s_env, capture_output=True, text=True,
                               timeout=600)
            secs = time.perf_counter() - t
            out = (r.stdout + r.stderr).replace("\r", "\n")
            if r.returncode != 0:
                raise SystemExit(f"push {' '.join(args)} failed:\n{out[-3000:]}\n--- s:\n"
                                 f"{(s / 'node.log').read_text()[-3000:]}")
            return out, secs

        def last_delivery() -> dict:
            with core.db() as c:
                rid = c.execute("SELECT max(id) FROM requests WHERE kind = 'file.offer'").fetchone()[0]
            d = person.get(f"/api/deliveries/{rid}")
            d.raise_for_status()
            return d.json()

        def held_on(sha: str):
            with core.db() as c:
                row = c.execute("SELECT held_on FROM blobs WHERE sha256 = %s", (sha,)).fetchone()
            return row[0] if row else "no blob"

        # 1. direct, into editor's inbox on d1
        out, secs = push("--to", "@editor", "--into", "renders", "-m", "C0028, window, v3")
        landed = d1 / "inbox" / "renders" / src.name
        assert landed.is_file() and sha_of(landed) == want, f"not landed whole: {out}"
        assert "delivered to @editor on d1" in out and "(direct)" in out, out
        d = last_delivery()
        assert d["status"] == "done" and d["delivered"]["via"] == "direct", d
        held = held_on(want)
        machines = sorted(h["machine"] for h in held)
        assert machines == ["d1", "s"], held
        asset = person.get(f"/api/assets/{d['delivered']['asset_id']}").json()
        f = asset["versions"][0]["files"][0]
        assert f["sha256"] == want and f["size"] == size, f
        media = person.get(f["url"])
        assert media.status_code == 404 and "d1" in media.text, (media.status_code, media.text[:300])
        # the post is in editor's DM with s, which james isn't in: read from core's database
        with core.db() as c:
            row = c.execute("""SELECT m.body, ch.kind FROM messages m JOIN channels ch ON ch.id = m.channel_id
                               WHERE m.id = %s""", (d["delivered"]["message_id"],)).fetchone()
        text = row[0]
        assert "@editor" in text and "direct" in text and row[1] == "dm", row
        post = {"id": d["delivered"]["message_id"]}
        print(f"ok  direct: {size >> 20} MiB s → d1 in {secs:.1f} s (the command, start to end), "
              f"{d['job']['message']}")
        print(f"    held on {machines}, /media 404, post [{post['id']}]: {text!r}")

        # 2. by the board: d2 has iroh off, so its fetch fails, s uploads, and d2 fetches from core
        out, secs = push("--to", "d2")
        landed = d2 / "inbox" / src.name
        assert landed.is_file() and sha_of(landed) == want, f"not landed whole: {out}"
        assert "(board)" in out, out
        d = last_delivery()
        assert d["status"] == "done" and d["delivered"]["via"] == "board" and d["jobs"] == 4, d
        assert held_on(want) is None, held_on(want)
        media = httpx.get(url + f["url"] if f["url"].startswith("/") else f["url"], timeout=60)
        assert media.status_code == 200 and hashlib.sha256(media.content).hexdigest() == want, media.status_code
        print(f"ok  board: s → core → d2 in {secs:.1f} s, 4 jobs; the blob stored, nothing held, /media serves it")
        print("all deliveries checks passed")
    finally:
        for p in procs:
            p.terminate()
        for p in procs:
            try:
                p.wait(10)
            except subprocess.TimeoutExpired:
                p.kill()
        core.stop()
        if a.keep:
            print("kept", scratch)
        else:
            shutil.rmtree(scratch, ignore_errors=True)


if __name__ == "__main__":
    main()
