"""Board links in the flatter board's shape (docs/dev/flatter-board.md, "Links and refs"; MB-823), and the one-time
rewrite of today's forms in what core stores (MB-828 runs it).

- **The forms:** `pointman://channel/N` opens a channel; `?post=M` at a post in it; `?thread=S` with the thread of post
  S open beside it; `?thread=S&post=M` at a reply in that thread. `[M]` stays a post, wherever it is. There's no
  `thread/` host: an old link the rewrite missed fails loudly rather than naming something else.
- **The rewrite** knows today's forms only: `thread/N?post=M` (and `&side=1`), an old channel's `channel/N`, and a
  bare `thr_N`. It reads no database (the move hands it its maps), so MB-828's script for files outside core uses it
  too. It isn't idempotent: after the move `channel/50` can't be told apart from old channel 50's link, so each text
  is rewritten once, in one pass."""

from __future__ import annotations

import re
from typing import NamedTuple

SCHEMES = ("pointman", "messageboard")
_SCHEME = "|".join(SCHEMES)
_ID = r"[1-9]\d{0,17}"
# a query's params, without dots, so a sentence's full stop after a link stays out of it
_QUERY = r"[\w%-]+=[\w%-]*(?:&[\w%-]+=[\w%-]*)*"
CHANNEL = re.compile(rf"(?:{_SCHEME})://channel/({_ID})/?(?:\?({_QUERY}))?")


class Link(NamedTuple):
    """Where a channel link opens: the channel, the post whose thread is open beside it, and the post it's at."""
    channel: int
    thread: int | None = None
    post: int | None = None


def channel_link(channel: int, *, thread: int | None = None, post: int | None = None,
                 scheme: str = "pointman") -> str:
    """The link to a channel, at a post in it, with a post's thread open beside it, or at a reply in that thread."""
    query = [f"thread={thread}"] if thread else []
    if post:
        query.append(f"post={post}")
    return f"{scheme}://channel/{channel}" + ("?" + "&".join(query) if query else "")


def post_link(channel: int, post: int, in_thread: int | None = None) -> str:
    """The link to a post: in its channel, or in the thread it's a reply in."""
    return channel_link(channel, thread=in_thread if in_thread != post else None, post=post)


def parse(url: str) -> Link | None:
    """A channel link's channel, thread and post; None for anything else (an old `thread/` link included)."""
    m = CHANNEL.fullmatch(url)
    if not m:
        return None
    q = _params(m[2])
    return Link(int(m[1]), _id(q.get("thread")), _id(q.get("post")))


def _params(query: str | None) -> dict[str, str]:
    return dict(p.partition("=")[::2] for p in query.split("&")) if query else {}


def _id(value: str | None) -> int | None:
    return int(value) if value and re.fullmatch(_ID, value) else None


# --- the one-time rewrite (MB-828) ---------------------------------------------------------------------------------

# one pass over the text, so nothing a rewrite writes is read again: a Markdown link to an old channel (which becomes
# plain text), an old thread or channel link, and a bare thread id
_OLD = re.compile(
    rf"\[(?P<label>[^\]\n]{{1,300}})\]\((?P<md>(?P<md_scheme>{_SCHEME})://channel/(?P<md_n>{_ID})/?"
    rf"(?:\?(?P<md_query>{_QUERY}))?)\)"
    rf"|(?P<scheme>{_SCHEME})://(?P<host>thread|channel)/(?P<n>{_ID})/?(?![\w-])(?:\?(?P<query>{_QUERY}))?"
    rf"|(?<!\w)thr_(?P<thr>{_ID})(?!\w)")


def rewrite_board_links(text: str, *, merged: dict[int, int], thread_of: dict[int, int],
                        old_channels: dict[int, str], old_dms: dict[int, int] | None = None) -> str:
    """`text` with today's board links in the new forms (flatter-board.md, "Links and refs").

    - `merged`: an old DM thread's id -> its DM channel's id (every one, the oldest too, which maps to itself).
    - `thread_of`: a post that sits in a thread after the move -> that thread's first post (its new `in_thread`): a
      side reply's side_of, and the old thread of a merged DM thread's later posts.
    - `old_channels`: an old channel's id -> its name. Its link becomes the plain text `#name`, since the channel it
      named is gone.
    - `old_dms`: an old DM channel's id -> its DM channel's id. Its link becomes that DM's, its query kept.

    `thread/N` becomes `channel/N`, or `channel/D?thread=N` for an old DM thread merged into DM D, the oldest too
    (its posts are post N's thread now, as every merged one's are); `?post=M` stays, with `thread=` the thread M is a
    reply in, when it's one; `&side=1` becomes `thread=` M's thread. A bare
    `thr_N` becomes `ch_N` (`ch_D` when merged). An old channel in neither map is left as written."""
    old_dms = old_dms or {}

    def old_channel(n: int, scheme: str, query: str | None) -> str | None:
        if n in old_dms:
            return channel_link(old_dms[n], scheme=scheme) + (f"?{query}" if query else "")
        return f"#{old_channels[n]}" if old_channels.get(n) else None

    def thread(scheme: str, n: int, query: str | None) -> str:
        q = _params(query)
        channel = merged.get(n, n)
        post, side = _id(q.pop("post", None)), q.pop("side", None) == "1"
        if post is None:
            link = channel_link(channel, thread=n if n in merged else None, scheme=scheme)
        elif side:                                      # that post's side thread, which is now its thread
            in_thread = thread_of.get(post, post)
            link = channel_link(channel, thread=in_thread, post=post if in_thread != post else None, scheme=scheme)
        else:
            link = channel_link(channel, thread=thread_of.get(post), post=post, scheme=scheme)
        rest = "&".join(f"{k}={v}" for k, v in q.items())
        return link + ((("&" if "?" in link else "?") + rest) if rest else "")

    def one(m: re.Match) -> str:
        if m["thr"]:
            return f"ch_{merged.get(int(m['thr']), int(m['thr']))}"
        if m["md"]:
            got = old_channel(int(m["md_n"]), m["md_scheme"], m["md_query"])
            if got is None:
                return m[0]
            if not got.startswith("#"):
                return f"[{m['label']}]({got})"
            # plain text now: the label, with the name after it when the label doesn't say it already
            return got if m["label"] in (got, got[1:], m["md"]) else f"{m['label']} ({got})"
        if m["host"] == "channel":
            got = old_channel(int(m["n"]), m["scheme"], m["query"])
            return m[0] if got is None else got
        return thread(m["scheme"], int(m["n"]), m["query"])

    return _OLD.sub(one, text or "")
