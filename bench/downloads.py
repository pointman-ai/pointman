"""Image downloads from the board as the phone sees them (from Bali): cold connections (each file
on a fresh TLS connection, like the first image after the app wakes) and one warm HTTP/2
connection fetching a screenful in parallel. Same files every run.

    MB_TOKEN=... uv run python bench/downloads.py --label before-tuning
"""
import argparse
import json
import os
import subprocess
import time
from pathlib import Path

import httpx

BASE = os.environ.get("POINTMAN_SERVER", "https://acme.pointman.network")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--label", required=True)
    ap.add_argument("--query", default="", help="extra query for image URLs, e.g. w=1280")
    ap.add_argument("--thumb-query", default="", help="extra query for thumbnail URLs, e.g. w=320")
    args = ap.parse_args()
    c = httpx.Client(base_url=BASE, headers={"Authorization": f"Bearer {os.environ['MB_TOKEN']}"}, timeout=60)
    items = c.get("/v1/workspaces/ws_1/files", params={"limit": 200, "kind": "FILE_KIND_IMAGE"}).json()["files"]
    full = [f for it in items[120:200] for f in it["latest"]["renditions"] if f["role"] == "image"][:8]
    thumbs = [f for it in items[:60] for f in it["latest"]["renditions"] if f["role"] == "thumb"][:20]
    q = ("&" + args.query) if args.query else ""
    tq = ("&" + args.thumb_query) if args.thumb_query else ""
    cold = []
    for f in full:
        out = subprocess.run(["curl", "-s", "-o", "/dev/null", "-w", "%{time_starttransfer} %{time_total} %{size_download}",
                              BASE + f["url"] + q], capture_output=True, text=True).stdout.split()
        cold.append({"kb": round(float(out[2]) / 1e3), "ttfb": float(out[0]), "total": float(out[1])})
    with httpx.Client(http2=True, timeout=60) as h:
        h.get(BASE + "/api/health")
        t = time.perf_counter()
        import concurrent.futures as cf
        with cf.ThreadPoolExecutor(20) as pool:
            sizes = list(pool.map(lambda f: len(h.get(BASE + f["url"] + tq).content), thumbs))
        warm_thumbs = time.perf_counter() - t
        t = time.perf_counter()
        with cf.ThreadPoolExecutor(8) as pool:
            fsizes = list(pool.map(lambda f: len(h.get(BASE + f["url"] + q).content), full))
        warm_full = time.perf_counter() - t
    res = {"at": time.strftime("%Y-%m-%d %H:%M:%S"), "label": args.label,
           "cold_full_median_s": sorted(x["total"] for x in cold)[len(cold) // 2],
           "cold_full_mbps": round(sum(x["kb"] for x in cold) / 1e3 / sum(x["total"] - x["ttfb"] for x in cold), 2),
           "cold_full_kb": sum(x["kb"] for x in cold),
           "warm_20_thumbs_s": round(warm_thumbs, 2), "warm_20_thumbs_kb": round(sum(sizes) / 1e3),
           "warm_8_full_s": round(warm_full, 2),
           "warm_8_full_mb": round(sum(fsizes) / 1e6, 1)}
    print(json.dumps(res))
    with Path("bench/results/downloads.jsonl").open("a") as f:
        f.write(json.dumps(res) + "\n")


if __name__ == "__main__":
    main()
