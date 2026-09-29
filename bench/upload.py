"""Upload throughput against a live server: the old chunked path through the server
vs direct parallel parts to the bucket, across parallelism and part sizes.

    uv run python bench/upload.py --mb 100 --runs "chunked" "direct:8:16" "direct:16:16"
    (direct:<parallel>:<part MiB>)

Uses agent.toml's server and daemon token. Every blob it makes is deleted afterwards
through the admin API (admin_token), so the bucket isn't left with random data."""

import argparse
import json
import os
import tempfile
import time
from pathlib import Path

import httpx

from messageboard.agent import config
from messageboard.agent.client import Client


def run_small(cfg, spec: str) -> dict:
    """small:<count>:<KB>:<oneshot|classic>: many small files one after another, like a
    folder of images (each one its own upload)."""
    _, count, kb, mode = spec.split(":")
    client = Client(cfg.server, cfg.token)
    if mode == "classic":
        client._one_shot = False
    paths = []
    for _ in range(int(count)):
        f = tempfile.NamedTemporaryFile(suffix=".bin", delete=False)
        f.write(os.urandom(int(kb) * 1024))
        f.close()
        paths.append(Path(f.name))
    try:
        t = time.monotonic()
        shas = [client.upload(p, "application/octet-stream") for p in paths]
        dt = time.monotonic() - t
    finally:
        for p in paths:
            p.unlink()
    return {"spec": spec, "mb": round(int(count) * int(kb) / 1024, 1), "seconds": round(dt, 1),
            "MBps": round(int(count) * int(kb) / 1024 / dt, 2), "per_file_s": round(dt / int(count), 2),
            "sha": shas}


def run(cfg, spec: str, mb: int) -> dict:
    if spec.startswith("small:"):
        return run_small(cfg, spec)
    data = os.urandom(mb << 20)
    with tempfile.NamedTemporaryFile(suffix=".bin", delete=False) as f:
        f.write(data)
        path = Path(f.name)
    try:
        if spec == "chunked":
            client = Client(cfg.server, cfg.token)
        else:
            _, parallel, part = spec.split(":")
            client = Client(cfg.server, cfg.token, parallel=int(parallel), part_size=int(part) << 20)
        t = time.monotonic()
        sha = client.upload(path, "application/octet-stream", direct=spec != "chunked")
        dt = time.monotonic() - t
        return {"spec": spec, "mb": mb, "seconds": round(dt, 1), "MBps": round(len(data) / 1e6 / dt, 2), "sha": sha}
    finally:
        path.unlink()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--mb", type=int, default=100)
    ap.add_argument("--runs", nargs="+", default=["chunked", "direct:4:16", "direct:8:16", "direct:16:16"])
    ap.add_argument("--out", default="bench/results/upload.jsonl")
    args = ap.parse_args()
    cfg = config.load()
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    made = []
    try:
        for spec in args.runs:
            r = run(cfg, spec, args.mb)
            made += r["sha"] if isinstance(r["sha"], list) else [r["sha"]]
            r["at"] = time.strftime("%Y-%m-%d %H:%M:%S")
            r["server"] = cfg.server
            print(f"{spec:>22}  {r['mb']} MB in {r['seconds']:6.1f}s  = {r['MBps']:5.2f} MB/s"
                  + (f"  ({r['per_file_s']} s per file)" if "per_file_s" in r else ""), flush=True)
            with out.open("a") as f:
                f.write(json.dumps(r) + "\n")
    finally:
        if made and cfg.admin_token:
            httpx.post(f"{cfg.server}/api/admin/blobs/delete", json={"sha256": made},
                       headers={"Authorization": f"Bearer {cfg.admin_token}"}, timeout=60)


if __name__ == "__main__":
    main()
