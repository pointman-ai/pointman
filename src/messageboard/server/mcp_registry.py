"""The public MCP registry, searched for an agent's need (EXT-177, part (e) of EXT-172; James picked C · Relaxed,
thread 73687 [73734]): its servers come back from find_extensions as `source: registry`, after what the agent has
and the workspace's own.

**Trust** (thread 73687 [73738]): the registry checks that a publisher owns its name (a domain, or a GitHub account),
not that it's the service it's named after (`com.foreverworks/notion` isn't Notion). So a server counts as
`verified` only when its name is a domain's and it runs on that domain (`com.notion/notion` at mcp.notion.com): its
maker runs it. Anyone else's package, and an `io.github.<user>` name, is `community`. Verified ones an agent adds with
no tap; the rest wait for an owner's (mcp_access).

One GET per need, a few seconds at most, kept 10 minutes. The registry down or slow is no match from it, never an
error: the agent still gets what it has and the workspace's own.
"""

from __future__ import annotations

import os
import time
from urllib.parse import urlsplit

import httpx

URL = os.environ.get("POINTMAN_MCP_REGISTRY") or "https://registry.modelcontextprotocol.io"
WAIT = 4.0
KEEP = 600
_kept: dict[str, tuple[float, list[dict]]] = {}


def servers(need: str) -> list[dict]:
    """The registry's latest active servers for `need`, as it gives them (`server` with its `_meta`), at most 20."""
    q = " ".join(need.split())[:100]
    if (hit := _kept.get(q)) and time.monotonic() - hit[0] < KEEP:
        return hit[1]
    try:
        r = httpx.get(f"{URL}/v0/servers", params={"search": q, "limit": 20}, timeout=WAIT)
        r.raise_for_status()
        got = [e for e in r.json().get("servers") or [] if isinstance(e, dict) and isinstance(e.get("server"), dict)]
    except (httpx.HTTPError, ValueError):
        return []
    official = lambda e: (e.get("_meta") or {}).get("io.modelcontextprotocol.registry/official") or {}  # noqa: E731
    active = [e for e in got if official(e).get("status", "active") == "active" and official(e).get("isLatest", True)]
    _kept[q] = (time.monotonic(), active)
    return active


def domain(name: str) -> str | None:
    """A name's domain when it's a domain's (`com.notion/notion` -> notion.com), None for a GitHub account's."""
    ns = name.split("/", 1)[0]
    if not ns or ns.startswith("io.github."):
        return None
    return ".".join(reversed(ns.split(".")))


def trust(s: dict) -> str:
    """verified: a domain's name, run on that domain; else community."""
    d = domain(s.get("name") or "")
    hosts = [urlsplit(r.get("url") or "").hostname or "" for r in s.get("remotes") or [] if isinstance(r, dict)]
    return "verified" if d and any(h == d or h.endswith("." + d) for h in hosts) else "community"


def auth(s: dict) -> str:
    """key when a remote header or a package variable is a secret, else none (an OAuth one says so only on use)."""
    held = [h for r in s.get("remotes") or [] for h in r.get("headers") or []] + \
        [v for p in s.get("packages") or [] for v in p.get("environmentVariables") or []]
    return "key" if any(isinstance(v, dict) and v.get("isSecret") for v in held) else "none"


def lookup(name: str) -> dict | None:
    """One server by its exact registry name (`com.notion/notion`), its latest active version."""
    return next((e["server"] for e in servers(name) if e["server"].get("name") == name), None)


def remote(s: dict) -> str | None:
    """The Streamable HTTP endpoint it runs at, if it has one (a package-only server runs on a machine instead)."""
    return next((r["url"] for r in s.get("remotes") or [] if isinstance(r, dict) and r.get("url")
                 and r.get("type") in ("streamable-http", "http")), None)


def needs_key(s: dict) -> bool:
    return any(h.get("isSecret") and h.get("isRequired") for r in s.get("remotes") or [] for h in r.get("headers") or []
               if isinstance(h, dict))


def signs_in(url: str) -> bool:
    """Whether it asks for an OAuth sign-in: its endpoint answers an MCP initialize with 401."""
    try:
        r = httpx.post(url, timeout=WAIT, json={"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "pointman", "version": "1"}}},
            headers={"Accept": "application/json, text/event-stream"})
    except httpx.HTTPError:
        return False
    return r.status_code == 401


def local_name(name: str, taken: set[str]) -> str:
    """A workspace server's name for it: its last part (`notion`), else with its domain's (`notion-foreverworks`)."""
    clean = lambda t: "".join(c if c.isalnum() else "-" for c in t.lower()).strip("-")[:32]  # noqa: E731
    if name.startswith("https://"):      # one found on the web: its host's main label (mcp.notion.com -> notion)
        labels = [p for p in (urlsplit(name).hostname or "").split(".") if p not in ("mcp", "www", "api")]
        name = labels[-2] if len(labels) >= 2 else (labels[0] if labels else "server")
    first = clean(name.rsplit("/", 1)[-1])
    if first and first not in taken and not first.startswith("pointman"):
        return first
    return clean(f"{first}-{(domain(name) or name).split('.')[0]}")
