"""What one answer has read already (TYPES-15): the channels, posts, threads, members and items its reads looked up, so
its Linked (typed/convert.linked) takes those rows rather than reading them again, and each kind is read at most once.

A typed request starts one (typed/routes.py; GetLaunch's parts share their request's). The reads that look these up
keep their rows here, and Linked keeps to its own rule of what the reader may see:
- a channel is kept only by a read that checked the reader may see it (`channels`), and counts in its own workspace;
- a post or a thread's first post (`messages`) counts once it isn't deleted and its channel is one of those;
- a member (`members`) once a read says they're in the answer's workspace, or they wrote one of those posts;
- an item (`items`) of the answer's workspace.
Anything else, Linked reads as before. A write to the tables these come from (or one that doesn't say which) forgets
them all (pg.py), so nothing read before a change is summarised after it."""

from __future__ import annotations

from contextvars import ContextVar

ROWS: ContextVar["Rows | None"] = ContextVar("answer_rows", default=None)


class Rows:
    def __init__(self):
        self.catalogues: dict[tuple, dict] = {}  # request-local, keyed by connection and complete visibility/pin scope
        self.channels: dict[int, object] = {}     # those the reader may see (id, kind, name, workspace_id)
        self.messages: dict[int, object] = {}     # posts and threads' first posts, any the answer read
        self.members: dict[int, object] = {}      # by id: any the answer read (id, kind, handle, name, avatar_sha)
        self.here: set[tuple[int, int]] = set()   # (member, workspace): in it, as a read checked
        self.items: dict[int, object] = {}        # tasks, epics, projects, initiatives: their rows, any the answer read
        self.numbers: dict[tuple[str, int | None], dict[str, int]] = {}   # (kind, workspace): {name: its number}
        self.attached: dict[int, list] = {}       # each post's files as conversations.attached gave them (VEL-9)

    def channel(self, n: int, workspace: int):
        """A channel of the workspace the reader may see."""
        r = self.channels.get(n)
        return r if r is not None and r["workspace_id"] == workspace else None

    def message(self, n: int, workspace: int, *columns: str):
        """A message the reader may see, with `columns` read: not deleted, in a channel of the workspace they may
        see."""
        r = self.messages.get(n)
        if (r is None or any(k not in r for k in columns) or r["deleted"]
                or self.channel(r["channel_id"], workspace) is None):
            return None
        return r

    def post(self, n: int, workspace: int):
        return self.message(n, workspace, "author_id", "body", "created_at")

    def thread(self, n: int, workspace: int):
        """A thread's first post, with its title."""
        r = self.message(n, workspace, "title")
        return r if r is not None and r["thread_id"] is None else None

    def member(self, n: int, workspace: int, wrote: set[int]):
        """A member the reader may see: in the workspace, or one who `wrote` a post they may see (`authors`)."""
        r = self.members.get(n)
        return r if (r is not None and "avatar_sha" in r
                     and (r["kind"] != "agent" or "client_extension" in r)
                     and ((n, workspace) in self.here or n in wrote)) else None

    def authors(self, workspace: int) -> set[int]:
        """Who wrote the posts the reader may see in the workspace."""
        return {r["author_id"] for n, r in self.messages.items()
                if "author_id" in r and self.message(n, workspace) is not None}

    def item(self, n: int, workspace: int, *columns: str):
        """An item of the workspace, with `columns` read."""
        r = self.items.get(n)
        return r if r is not None and r["workspace_id"] == workspace and all(k in r for k in columns) else None

    def by_handle(self, handles) -> dict[str, object]:
        """Members the answer read, by handle (whoever they are: /v1 names people by handle)."""
        wanted = set(handles)
        return {r["handle"]: r for r in self.members.values() if r["handle"] in wanted}


def rows() -> Rows | None:
    return ROWS.get()


def channels(rows) -> None:
    """Channels the reader may see, as their read checked (with their id, kind, name and workspace_id)."""
    if (got := ROWS.get()) is not None:
        for r in rows:
            if {"id", "kind", "name", "workspace_id"} <= set(r.keys()):
                got.channels[r["id"]] = r


def messages(rows) -> None:
    """Messages read (with their id, thread_id, channel_id and deleted; a post's author_id, body and created_at, a
    thread's title, as read)."""
    if (got := ROWS.get()) is not None:
        for r in rows:
            if {"id", "thread_id", "channel_id", "deleted"} <= set(r.keys()):
                got.messages[r["id"]] = {**got.messages.get(r["id"], {}), **dict(r)}   # what each read has of it


def members(rows, workspace: int | None = None) -> None:
    """Members read (id, kind, handle, name, avatar_sha). `workspace`: they're in it, as the read checked (each one,
    or those its `in_workspace` column says)."""
    if (got := ROWS.get()) is not None:
        for r in rows:
            if {"id", "kind", "handle", "name"} <= set(r.keys()):
                got.members[r["id"]] = {**got.members.get(r["id"], {}), **dict(r)}
                if workspace is not None and ("in_workspace" not in r.keys() or r["in_workspace"]):
                    got.here.add((r["id"], workspace))


# the tables these rows come from
TABLES = {"channels", "channel_members", "messages", "post_blocks", "members", "workspace_members", "items", "agent_settings"}


def items(rows) -> None:
    """Items read (their rows: id, workspace_id and level, and what else the read has)."""
    if (got := ROWS.get()) is not None:
        for r in rows:
            if {"id", "workspace_id", "level"} <= set(r.keys()):
                got.items[r["id"]] = {**got.items.get(r["id"], {}), **dict(r)}


def forget(tables: set[str] | None = None) -> None:
    """A write to `tables` (None: it doesn't say which): what was read from them before it may have changed."""
    if (got := ROWS.get()) is not None and (tables is None or tables & TABLES):
        got.__init__()
    elif got is not None:
        if tables & {"extension_releases", "extension_holds"}:
            got.catalogues.clear()
        if tables & NAMED:
            got.numbers.clear()
        if tables & ATTACHED:
            got.attached.clear()


NAMED = {"members", "machines", "vault_items"}     # the tables names.py looks a name's number up in (TYPES-20)
# the tables a post's files are read from (conversations.attached, with each version's renditions and notes)
ATTACHED = {"message_attachments", "assets", "versions", "files", "notes", "projects"}


def numbers(kind: str, workspace: int | None) -> dict[str, int] | None:
    """The numbers of the `kind` names the answer has looked up or read already ({name: number}, names.py's `_clean`
    names), kept for its other lookups; None outside a typed answer."""
    got = ROWS.get()
    return None if got is None else got.numbers.setdefault((kind, workspace), {})
