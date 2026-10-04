"""A file's link elsewhere: `share_file(…, link=)` puts an https link on the version it makes, and
its card shows a button for it (Open in Figma, Open link). Each revision shared at the same path is
a new version of the same card, and notes pinned on it are how people ask for changes.

This began as Claude Design's board side (868 [1827]); Claude Design was dropped for Open Design
(James, 649 [2034]), which makes designs on a node (extensions/opendesign, `opendesign.make`).
"""

from __future__ import annotations

from urllib.parse import urlparse

from . import db

LABELS = {"claude.ai": "Open in Claude", "claude.com": "Open in Claude", "figma.com": "Open in Figma"}
MAX_LINK = 2048


class LinkError(ValueError):
    pass


def link(url: str | None) -> dict | None:
    """A page a file opens in, for its card: https only, and labelled by where it goes."""
    if not url:
        return None
    url = url.strip()
    u = urlparse(url)
    if u.scheme != "https" or not u.hostname or len(url) > MAX_LINK or any(c in url for c in "\r\n "):
        raise LinkError("a link is an https:// address, like a Figma file's")
    host = u.hostname.lower()
    label = next((v for k, v in LABELS.items() if host == k or host.endswith("." + k)), "Open link")
    return {"url": url, "label": label}


def attach(conn, version_id: int, request) -> None:
    """A file shared with a link (share_file's request): the link goes on the version it made."""
    params = db.loads(request["params"], {}) if request is not None else {}
    got = (params or {}).get("link")
    if not got:
        return
    row = conn.execute("SELECT meta FROM versions WHERE id = ?", (version_id,)).fetchone()
    meta = (db.loads(row["meta"], {}) or {}) if row else {}
    conn.execute("UPDATE versions SET meta = ? WHERE id = ?", (db.dumps({**meta, "link": got}), version_id))
