"""How long the app's first view of a screenful of thumbnails takes: the thumbnail
URLs from the feed, fetched 6 at a time (like URLSession) over HTTP/2 where offered.

    uv run python bench/media.py --n 20
"""
import argparse
import asyncio
import json
import os
import time
from pathlib import Path

import httpx

from messageboard import local as config


async def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--n", type=int, default=20)
    ap.add_argument("--role", default="thumb")
    ap.add_argument("--token", default=os.environ.get("MB_TOKEN"))
    ap.add_argument("--label", default="")
    args = ap.parse_args()
    cfg = config.load()
    token = args.token or cfg.token
    async with httpx.AsyncClient(base_url=cfg.server, http2=True, headers={"Authorization": f"Bearer {token}"},
                                 timeout=60, follow_redirects=True,
                                 limits=httpx.Limits(max_connections=6)) as c:
        feed = (await c.get("/v1/workspaces/ws_1/files", params={"limit": 80})).json()["files"]
        urls = []
        for it in feed:
            for f in it["latest"]["renditions"]:
                if f["role"] == args.role:
                    urls.append(f["url"])
        urls = urls[: args.n]
        sem = asyncio.Semaphore(6)
        sizes = []

        async def get(u):
            async with sem:
                r = await c.get(u)
                sizes.append(len(r.content))
                return r.status_code

        t = time.perf_counter()
        codes = await asyncio.gather(*[get(u) for u in urls])
        dt = time.perf_counter() - t
    res = {"at": time.strftime("%Y-%m-%d %H:%M:%S"), "label": args.label, "role": args.role, "n": len(urls),
           "seconds": round(dt, 2), "kb": round(sum(sizes) / 1024), "ok": codes.count(200)}
    print(json.dumps(res))
    out = Path("bench/results/media.jsonl")
    out.parent.mkdir(parents=True, exist_ok=True)
    with out.open("a") as f:
        f.write(json.dumps(res) + "\n")


asyncio.run(main())
