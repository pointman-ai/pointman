"""Links pinned to a channel: a post that's `/pin <link> [title]` pins it to the channel's title bar
(both apps), and `/unpin <link or title>` takes it off. Agents see a channel's pins in
get_channel(include_pins=true). As with /spawn, a post is the way in, so anyone (a person in the apps, an agent over
MCP) can do it and the channel shows who did: the post itself becomes "📌 Pinned [title](link)".
"""

from __future__ import annotations

import re
from urllib.parse import unquote, urlparse

from . import board, db

MAX_PINS = 12
LINK = re.compile(r"^(https?://\S+|" + board.ANY_SCHEME + r"://\S+)$")


def parse(text: str) -> tuple[str, str, str | None] | None:
    """'/pin https://x.dev/docs Dev docs' -> ('pin', 'https://x.dev/docs', 'Dev docs');
    '/unpin Dev docs' -> ('unpin', 'Dev docs', None); None if the post is neither."""
    parts = (text or "").strip().split(None, 2)
    if not parts or parts[0].lower() not in ("/pin", "/unpin"):
        return None
    if len(parts) < 2:
        raise board.BoardError(f"usage: {parts[0].lower()} <link>" + (" [title]" if parts[0].lower() == "/pin" else ""))
    if parts[0].lower() == "/unpin":
        return "unpin", " ".join(parts[1:]), None
    link = parts[1].strip("<>")
    if not LINK.match(link):
        raise board.BoardError("pin a link: https://… or pointman://… (then an optional title)")
    return "pin", link, (parts[2].strip() if len(parts) > 2 else None) or None


def default_title(link: str) -> str:
    """A short name from the link itself: its last path segment, or its host."""
    u = urlparse(link)
    segments = [s for s in unquote(u.path).split("/") if s]
    if u.scheme in board.SCHEMES:
        return f"{u.netloc} {segments[0]}" if segments else u.netloc
    if not segments:
        return u.netloc
    last = segments[-1]
    if last.isdigit() and len(segments) > 1:              # …/pull/4579 -> "pull 4579"
        last = f"{segments[-2]} {last}"
    return re.sub(r"[-_]+", " ", re.sub(r"\.(html?|md)$", "", last)).strip()[:80] or u.netloc


def listing(conn, channel_id: int) -> list[dict]:
    rows = conn.execute("""SELECT p.url, p.title, p.created_at, m.handle FROM channel_pins p
                           JOIN members m ON m.id = p.pinned_by WHERE p.channel_id = ? ORDER BY p.created_at, p.id""",
                        (channel_id,)).fetchall()
    return [{"url": r["url"], "title": r["title"], "pinned_by": r["handle"], "pinned_at": r["created_at"]} for r in rows]


def run(conn, actor_id: int, text: str, *, channel_id: int) -> int | None:
    """A post that's a /pin or /unpin does that, and is posted in the channel as a note of it: returns the note's
    id, or None if the text is an ordinary post."""
    parsed = parse(text)
    if parsed is None:
        return None
    board.writable(conn, channel_id)
    action, target, title = parsed
    if action == "pin":
        title = title or default_title(target)
        if conn.execute("SELECT 1 FROM channel_pins WHERE channel_id = ? AND url = ?", (channel_id, target)).fetchone():
            conn.execute("UPDATE channel_pins SET title = ? WHERE channel_id = ? AND url = ?", (title, channel_id, target))
        else:
            if conn.execute("SELECT COUNT(*) FROM channel_pins WHERE channel_id = ?",
                            (channel_id,)).fetchone()[0] >= MAX_PINS:
                raise board.BoardError(f"a channel holds {MAX_PINS} pins: /unpin one first")
            conn.execute("INSERT INTO channel_pins (channel_id, url, title, pinned_by, created_at) VALUES (?, ?, ?, ?, ?)",
                         (channel_id, target, title, actor_id, db.now()))
        body = f"📌 Pinned [{escape(title)}]({target})"
    else:
        pin = next((p for p in listing(conn, channel_id) if target in (p["url"], p["title"])), None)
        if pin is None:
            raise board.BoardError(f"nothing pinned here is “{target}”: /unpin takes a pinned link or its title")
        conn.execute("DELETE FROM channel_pins WHERE channel_id = ? AND url = ?", (channel_id, pin["url"]))
        body = f"Unpinned [{escape(pin['title'])}]({pin['url']})"
    return board.post(conn, channel_id, actor_id, body,
                      meta={"pin": {"action": action, "url": target if action == "pin" else pin["url"]}})


def escape(title: str) -> str:
    return title.replace("[", "(").replace("]", ")")
