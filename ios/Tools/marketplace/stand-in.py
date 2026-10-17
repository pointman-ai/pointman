#!/usr/bin/env python3
"""A stand-in for the extensions marketplace on api.pointman.ai (docs/dev/marketplace.md), for the apps' UI tests
and renders until the index is live: the spec's five routes, answered from ios/MessageBoardTests/marketplace-fixture.json.

    python3 ios/Tools/marketplace/stand-in.py [port]        # 8765 if not said; the base is http://127.0.0.1:<port>

Search, tiers, kinds, sorts and 30-a-page cursors as the spec says. Icons, avatars and README images are made here:
a square of one colour per name. `{base}` in the fixture becomes this server's own address. Standard library only.
"""
import base64
import json
import struct
import sys
import zlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, unquote, urlparse

FIXTURE = Path(__file__).resolve().parents[2] / "MessageBoardTests" / "marketplace-fixture.json"
PAGE = 30
CARD = ("id", "publisher", "name", "repo", "summary", "version", "tier", "kind", "kinds", "publisher_name",
        "publisher_avatar", "platforms", "icon", "stars", "updated_at", "install")


def png(seed: str, size: int = 64) -> bytes:
    """A square PNG of one colour, the colour from `seed`."""
    h = zlib.crc32(seed.encode())
    rgb = bytes((80 + (h & 0x7F), 80 + ((h >> 8) & 0x7F), 80 + ((h >> 16) & 0x7F)))
    raw = b"".join(b"\x00" + rgb * size for _ in range(size))

    def chunk(kind: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b""))


def score(e: dict, words: list[str]) -> int:
    """How well `e` matches every word (0: it doesn't): the name and id first, then summary, keywords, publisher."""
    total = 0
    for w in words:
        name, id = e["name"].lower(), e["id"].lower()
        if w == id or w == name:
            total += 100
        elif name.startswith(w) or id.startswith(w):
            total += 50
        elif w in name or w in id:
            total += 30
        elif w in e["summary"].lower():
            total += 10
        elif any(w in k.lower() for k in e.get("keywords", [])):
            total += 8
        elif w in e["publisher"].lower() or w in (e.get("publisher_name") or "").lower():
            total += 5
        else:
            return 0
    return total


class Index:
    def __init__(self, base: str):
        text = FIXTURE.read_text().replace("{base}", base)
        self.details = json.loads(text)["extensions"]

    @staticmethod
    def card(e: dict) -> dict:
        return {k: e.get(k) for k in CARD}

    def search(self, q: dict) -> dict:
        words = q.get("q", [""])[0].lower().split()
        tiers = set(filter(None, q.get("tier", [""])[0].split(",")))
        kind = q.get("kind", [""])[0]
        sort = q.get("sort", [""])[0] or ("relevance" if words else "updated")
        found = [(score(e, words) if words else 1, e) for e in self.details]
        found = [(s, e) for s, e in found if s and (not tiers or e["tier"] in tiers)
                 and (not kind or kind == e["kind"] or kind in e.get("kinds", []))]
        keys = {
            "relevance": lambda se: (-se[0], -se[1]["stars"], se[1]["name"].lower()),
            "popular": lambda se: (-se[1]["stars"], se[1]["name"].lower()),
            "updated": lambda se: (se[1]["updated_at"], se[1]["name"].lower()),
            "name": lambda se: se[1]["name"].lower(),
        }
        if sort not in keys:
            raise ValueError(f"sort is relevance, popular, updated or name, not {sort!r}")
        found.sort(key=keys[sort], reverse=False)
        if sort == "updated":
            found.reverse()
        cursor = q.get("cursor", [""])[0]
        start = int(base64.urlsafe_b64decode(cursor.encode()).decode()) if cursor else 0
        page = [self.card(e) for _, e in found[start:start + PAGE]]
        more = start + PAGE < len(found)
        return {"items": page, "next": base64.urlsafe_b64encode(str(start + PAGE).encode()).decode() if more else None}

    def detail(self, publisher: str, id: str) -> dict | None:
        for e in self.details:
            if e["publisher"] == publisher and e["id"] == id:
                out = dict(e)
                out.setdefault("readme_html", "<p>" + e["summary"] + "</p>")
                return out
        return None

    def publisher(self, publisher: str) -> dict | None:
        mine = [e for e in self.details if e["publisher"] == publisher]
        if not mine:
            return None
        first = mine[0]
        return {"publisher": publisher, "name": first.get("publisher_name") or publisher,
                "avatar": first.get("publisher_avatar"), "tier": first["tier"], "extensions": [self.card(e) for e in mine]}


class Handler(BaseHTTPRequestHandler):
    index: Index
    hits: list[str] = []

    def log_message(self, *args):    # quiet: the tests read the answers, not the log
        pass

    def send(self, status: int, body: bytes, kind: str = "application/json"):
        self.send_response(status)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Access-Control-Allow-Origin", "*")
        self.send_header("Cache-Control", "public, max-age=300")
        self.end_headers()
        self.wfile.write(body)

    def json(self, status: int, value):
        self.send(status, json.dumps(value).encode())

    def do_GET(self):
        url = urlparse(self.path)
        Handler.hits.append(self.path)
        parts = [unquote(p) for p in url.path.strip("/").split("/")]
        if parts[:2] != ["v1", "marketplace"]:
            return self.json(404, {"message": "Not a marketplace route."})
        rest = parts[2:]
        try:
            if rest == ["extensions"]:
                return self.json(200, self.index.search(parse_qs(url.query)))
            if len(rest) == 3 and rest[0] == "extensions":
                d = self.index.detail(rest[1], rest[2])
                return self.json(200, d) if d else self.json(404, {"message": "No such extension."})
            if len(rest) == 2 and rest[0] == "publishers":
                p = self.index.publisher(rest[1])
                return self.json(200, p) if p else self.json(404, {"message": "No such publisher."})
            if rest == ["index.json"]:
                return self.json(200, {"items": [Index.card(e) for e in self.index.details]})
            if rest and rest[0] in ("icons", "media") and rest[-1].endswith(".png"):
                return self.send(200, png("/".join(rest), 256 if rest[0] == "icons" else 96), "image/png")
        except ValueError as e:
            return self.json(422, {"message": str(e)})
        self.json(404, {"message": "Not a marketplace route."})


def main():
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 8765
    Handler.index = Index(f"http://127.0.0.1:{port}")
    server = ThreadingHTTPServer(("127.0.0.1", port), Handler)
    print(f"marketplace stand-in on http://127.0.0.1:{port}", flush=True)
    server.serve_forever()


if __name__ == "__main__":
    main()
