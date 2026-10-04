"""Claude Design on the board (docs/dev/extensions.md#claude-design; loupe's shape, thread 868 [1827]).

It comes with a claude.ai login, so nothing is installed: what the board adds is where designs show.
- **Who can make designs:** resident Claude Code agents (the agent registry), which live in an
  interactive session signed in to claude.ai; headless runs don't have its tools. Profiles, the
  mention list and who_is_available say so.
- **A design is a file card:** the agent shares a still of it with `share_file(…, link=<its claude.ai
  link>)`, and the card shows **Open in Claude**. Each revision shared at the same path is a new
  version of the same card, and notes pinned on the still are how people ask for changes.
"""

from __future__ import annotations

from urllib.parse import urlparse

from . import db

LABELS = {"claude.ai": "Open in Claude", "claude.com": "Open in Claude", "figma.com": "Open in Figma"}
MAX_LINK = 2048


class LinkError(ValueError):
    pass


def designers(conn, workspace_id: int = 1) -> set[int]:
    """The members who can make designs: resident Claude Code agents."""
    return {r[0] for r in conn.execute("""SELECT member_id FROM agent_settings WHERE workspace_id = ?
                                          AND resident = 1 AND client = 'claude'""", (workspace_id,))}


def link(url: str | None) -> dict | None:
    """A page a file opens in, for its card: https only, and labelled by where it goes."""
    if not url:
        return None
    url = url.strip()
    u = urlparse(url)
    if u.scheme != "https" or not u.hostname or len(url) > MAX_LINK or any(c in url for c in "\r\n "):
        raise LinkError("a link is an https:// address, like the design's claude.ai link")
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
