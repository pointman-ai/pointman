"""References (docs/dev/references.md, MB-611; James, thread 2141 [18715], [18780]): every object an answer names comes
back as one Ref, `{kind, id, label, url, state, image}`, resolved for the person reading. A page of answers asks for
what it names first (`want_*`), then `resolve()` looks them all up in a fixed number of queries, however many there
are, and `get()` hands each back.

- **States:** `open`; `done` for a closed item, an archived project or channel, a despawned agent, a workflow run
  that's over (done or failed: its summary in Linked says which); `missing` for one that's gone; `no_access` for one
  in another workspace, or a post or channel the reader can't see (a DM they're not in; patchbay, thread 2141
  [18970]), whose label is only what was written and which has no address. Without a reader, every post and channel
  is `no_access`.
- **Addresses** are the apps' (`AppModel.route(for:)`): member/<handle>, item/<ref>, project/<key>, channel/<n>
  (`?post=<m>`, `?thread=<s>&post=<m>` for a reply: board_links.py), project/<key>?milestone=|sprint=|label= for
  those, and workflow/flow_<n> (`?run=flowrun_<n>` for one of its runs; MB-657). A channel's label is its bare name as
  stored, no `#` (names repeat: its id tells it apart), a DM's the names of its people besides the reader."""

from __future__ import annotations

import re
from urllib.parse import quote, urlsplit

from . import board_links

CLOSED = ("done", "dropped")
OVER = ("done", "failed")          # a workflow run's states that end it (workflow_runs.state)
GITHUB = re.compile(r"https://github\.com/([^/\s]+)/([^/\s]+)/(pull|issues|commit)/([0-9A-Za-z]+)")
POINTMAN = re.compile(r"(?:pointman|messageboard|dailies)://(member|item|project|channel|asset|node|machine|run|"
                      r"extension|workflow|secret)/([^?\s#]+)")


def marks(ids) -> str:
    return ",".join("?" * len(ids))


def ref(kind: str, id: str, label: str, url: str, state: str = "open", image: str | None = None) -> dict:
    return {"kind": kind, "id": id, "label": label, "url": url, "state": state, "image": image}


def link(url: str) -> dict:
    """A link as a Ref: a pointman:// address as its kind, a GitHub PR, issue or commit by its short name, else the
    address itself."""
    if m := POINTMAN.match(url):
        return ref(m[1].replace("asset", "file"), m[2], m[2], url)
    if m := GITHUB.match(url):
        what = {"pull": "#", "issues": "#", "commit": "@"}[m[3]]
        short = m[4][:8] if m[3] == "commit" else m[4]
        return ref("link", url, f"{m[1]}/{m[2]}{what}{short}", url)
    u = urlsplit(url)
    return ref("link", url, (u.netloc + u.path).rstrip("/") or url, url)


class Refs:
    """The objects one answer names, for one reader in one workspace."""

    def __init__(self, conn, workspace_id: int, reader: int | None = None, *, signer=None):
        self.conn, self.ws, self.reader, self.signer = conn, workspace_id, reader, signer
        self._visible: set[int] | None = None
        self.member_ids: set[int] = set()
        self.item_ids: set[int] = set()
        self.post_ids: set[int] = set()
        self.channel_ids: set[int] = set()
        self.workflow_ids: set[int] = set()
        self.run_ids: set[int] = set()
        self.members: dict[int, dict] = {}
        self.items: dict[int, dict] = {}
        self.posts: dict[int, dict] = {}
        self.channels: dict[int, dict] = {}
        self.workflows: dict[int, dict] = {}
        self.other_keys: dict[str, set[str]] = {}       # refkinds' (MB-659): calls, runs, jobs, machines…
        self.other: dict[str, dict[str, dict]] = {}
        self.runs: dict[int, dict] = {}

    def want_member(self, mid: int | None) -> None:
        if mid:
            self.member_ids.add(mid)

    def want_item(self, iid: int | None) -> None:
        if iid:
            self.item_ids.add(iid)

    def want_channel(self, cid: int | None) -> None:
        if cid:
            self.channel_ids.add(cid)

    def want_post(self, pid: int | None) -> None:
        if pid:
            self.post_ids.add(pid)

    def want_workflow(self, wid: int | None) -> None:
        if wid:
            self.workflow_ids.add(wid)

    def want_workflow_run(self, rid: int | None) -> None:
        if rid:
            self.run_ids.add(rid)

    def want(self, kind: str, target: str) -> None:
        """One a text names (text_refs.py): its kind, and its id or name."""
        from . import refkinds
        if kind in refkinds.KINDS:
            self.other_keys.setdefault(kind, set()).add(target)
            return
        n = int(target) if target.isdigit() else None
        {"person": self.want_member, "agent": self.want_member, "item": self.want_item,
         "post": self.want_post, "channel": self.want_channel, "workflow": self.want_workflow,
         "workflow_run": self.want_workflow_run}.get(kind, lambda _: None)(n)

    def visible(self, channel_id: int) -> bool:
        """Whether the reader may read this channel (search.visible_channels: not deleted, and a channel or a DM
        they're in)."""
        if self.reader is None:
            return False
        if self._visible is None:
            from . import search
            self._visible = set(search.visible_channels(self.conn, self.reader, self.ws))
        return channel_id in self._visible

    def resolve(self) -> Refs:
        c = self.conn
        if ids := sorted(self.member_ids):
            for r in c.execute(f"SELECT id, handle, kind, avatar_sha, despawned_at FROM members WHERE id IN ({marks(ids)})",
                               ids):
                image = self.signer(r["avatar_sha"], "avatar.webp") if self.signer and r["avatar_sha"] else None
                self.members[r["id"]] = ref("person" if r["kind"] == "human" else "agent", f"mem_{r['id']}",
                                            f"@{r['handle']}", f"pointman://member/{r['handle']}",
                                            "done" if r["despawned_at"] else "open", image)
        if ids := sorted(self.item_ids):
            for r in c.execute(f"""SELECT id, workspace_id, level, ref, title, category, archived_at FROM items
                                   WHERE id IN ({marks(ids)})""", ids):
                key = r["ref"] or f"item_{r['id']}"
                project = r["level"] == "project"
                if r["workspace_id"] != self.ws:
                    self.items[r["id"]] = ref("project" if project else "item", f"item_{r['id']}", key, "",
                                              "no_access")
                    continue
                closed = r["category"] in CLOSED or (project and r["archived_at"])
                self.items[r["id"]] = ref("project" if project else "item", f"item_{r['id']}", f"{key} · {r['title']}",
                                          f"pointman://{'project' if project else 'item'}/{key}",
                                          "done" if closed else "open")
        posts, chans = [], []
        if ids := sorted(self.post_ids):
            posts = c.execute(f"""SELECT m.id, m.channel_id, m.in_thread, m.deleted, ch.workspace_id, ch.kind, ch.name
                                  FROM messages m JOIN channels ch ON ch.id = m.channel_id
                                  WHERE m.id IN ({marks(ids)})""", ids).fetchall()
        if ids := sorted(self.channel_ids):
            chans = c.execute(f"""SELECT id, kind, name, workspace_id, archived_at FROM channels
                                  WHERE id IN ({marks(ids)})""", ids).fetchall()

        def seen(r, cid: int) -> bool:
            return r["workspace_id"] == self.ws and self.visible(cid)

        # a DM's pill names its people, so the DMs on the page are looked up together
        people = self._dm_people({r["channel_id"] for r in posts if r["kind"] == "dm" and seen(r, r["channel_id"])}
                                 | {r["id"] for r in chans if r["kind"] == "dm" and seen(r, r["id"])})
        for r in posts:
            if not seen(r, r["channel_id"]):
                self.posts[r["id"]] = ref("post", f"post_{r['id']}", f"[{r['id']}]", "", "no_access")
                continue
            where = channel_label(r["kind"], r["name"], r["channel_id"], people.get(r["channel_id"]))
            self.posts[r["id"]] = ref("post", f"post_{r['id']}", f"[{r['id']}] in {where}",
                                      board_links.post_link(r["channel_id"], r["id"], r["in_thread"]),
                                      "missing" if r["deleted"] else "open")
        for r in chans:
            if not seen(r, r["id"]):
                self.channels[r["id"]] = ref("channel", f"ch_{r['id']}", f"channel {r['id']}", "", "no_access")
                continue
            self.channels[r["id"]] = ref("channel", f"ch_{r['id']}",
                                         channel_label(r["kind"], r["name"], r["id"], people.get(r["id"])),
                                         board_links.channel_link(r["id"]),
                                         "done" if r["archived_at"] is not None else "open")
        self._workflows()
        self._others()
        return self

    def _dm_people(self, ids: set[int]) -> dict[int, list[str]]:
        """Who each DM is with besides the reader, by name, in one query: the sidebar's words for it (the spec's
        `members`). A DM with only the reader in it names them."""
        if not ids:
            return {}
        got: dict[int, list[tuple[int, str]]] = {}
        for r in self.conn.execute(f"""SELECT cm.channel_id, m.id, m.name FROM channel_members cm
                                       JOIN members m ON m.id = cm.member_id
                                       WHERE cm.channel_id IN ({marks(ids)}) AND cm.left_at IS NULL
                                       ORDER BY m.handle""", sorted(ids)):
            got.setdefault(r["channel_id"], []).append((r["id"], r["name"]))
        return {cid: [n for mid, n in them if mid != self.reader] or [n for _, n in them] for cid, them in got.items()}

    def _others(self) -> None:
        """refkinds' kinds (MB-659): one statement a kind, each seen one's Ref, no_access for the rest."""
        from . import refkinds
        for kind, keys in self.other_keys.items():
            rows = refkinds.load(self.conn, self.ws, kind, keys, self.reader)
            self.other[kind] = {
                k: refkinds.ref_of(kind, k, r)
                if refkinds.sees(self.conn, kind, r, self.ws, self.reader, self.visible)
                else refkinds.unseen(kind, k, "", "no_access") for k, r in rows.items()}

    def _workflows(self) -> None:
        """Workflows and their runs (MB-657): a workspace's own, by its title."""
        from .workflows import title

        c = self.conn
        runs = c.execute(f"""SELECT id, workflow_id, state FROM workflow_runs WHERE id IN ({marks(self.run_ids)})""",
                         sorted(self.run_ids)).fetchall() if self.run_ids else []
        self.workflow_ids |= {r["workflow_id"] for r in runs}
        flows = {}
        if ids := sorted(self.workflow_ids):
            for r in c.execute(f"SELECT id, workspace_id, name, text FROM workflows WHERE id IN ({marks(ids)})", ids):
                flows[r["id"]] = r
                self.workflows[r["id"]] = (
                    ref("workflow", f"flow_{r['id']}", r["name"], "", "no_access") if r["workspace_id"] != self.ws
                    else ref("workflow", f"flow_{r['id']}", title(r), f"pointman://workflow/flow_{r['id']}"))
        for r in runs:
            w, rid = flows.get(r["workflow_id"]), f"flowrun_{r['id']}"
            if w is None or w["workspace_id"] != self.ws:
                self.runs[r["id"]] = ref("workflow_run", rid, rid, "", "no_access")
                continue
            self.runs[r["id"]] = ref("workflow_run", rid, f"{title(w)} · run {r['id']}",
                                     f"pointman://workflow/flow_{w['id']}?run={rid}",
                                     "done" if r["state"] in OVER else "open")

    # each one asked for, or a missing Ref when it's gone
    def member(self, mid: int | None) -> dict | None:
        if not mid:
            return None
        return self.members.get(mid) or ref("person", f"mem_{mid}", "someone who's gone", "", "missing")

    def item(self, iid: int | None, written: str | None = None) -> dict | None:
        if not iid:
            return None
        return self.items.get(iid) or ref("item", f"item_{iid}", written or f"item_{iid}", "", "missing")

    def post(self, pid: int | None) -> dict | None:
        if not pid:
            return None
        return self.posts.get(pid) or ref("post", f"post_{pid}", f"[{pid}]", "", "missing")

    def workflow(self, wid: int | None, written: str | None = None) -> dict | None:
        if not wid:
            return None
        return self.workflows.get(wid) or ref("workflow", f"flow_{wid}", written or f"flow_{wid}", "", "missing")

    def workflow_run(self, rid: int | None, written: str | None = None) -> dict | None:
        if not rid:
            return None
        return self.runs.get(rid) or ref("workflow_run", f"flowrun_{rid}", written or f"flowrun_{rid}", "", "missing")

    def named(self, kind: str, target: str, written: str) -> dict:
        """What a text names, as its Ref (text_refs.py): looked up when it's one of these, else by its address. One
        the reader can't open is labelled with only what was written."""
        got = self._named(kind, target, written)
        return {**got, "label": written} if got and got["state"] == "no_access" else got

    def _named(self, kind: str, target: str, written: str) -> dict:
        n = int(target) if target.isdigit() else 0
        if kind in ("person", "agent"):
            return self.member(n)
        if kind == "item":
            return self.item(n, written)
        if kind == "post":
            return self.post(n)
        if kind == "channel":
            return self.channel(n)
        if kind == "workflow":     # (a name no workflow had when MB-657 converted them: missing)
            return self.workflow(n, written) if n else ref("workflow", "", written, "", "missing")
        if kind == "workflow_run":
            return self.workflow_run(n, written)
        from . import refkinds
        if kind in refkinds.KINDS:
            return self.other.get(kind, {}).get(target) or refkinds.unseen(kind, target, written, "missing")
        if kind == "label":
            key, _, name = target.partition("/")
            return label(key, name)
        if kind == "link":
            return link(target)
        if kind == "file":
            return ref("file", f"file_{target}", written, f"pointman://asset/{target}")
        return ref(kind, target, target, f"pointman://{kind}/{quote(target, safe='')}")

    def channel(self, cid: int | None) -> dict | None:
        if not cid:
            return None
        return self.channels.get(cid) or ref("channel", f"ch_{cid}", f"channel {cid}", "", "missing")


def channel_label(kind: str, name: str | None, channel_id: int, people: list[str] | None = None) -> str:
    """A channel's words on its pill: its bare name as stored, no `#` (the apps show names with no display rules and
    mark a channel with an icon: loupe, 2800 [33102], [33454]); a DM's, its people's names, as the sidebar has them."""
    if kind == "dm":
        return ", ".join(people) if people else "a DM"
    return name or f"channel {channel_id}"


def milestone(project_key: str | None, mid: int, slug: str) -> dict:
    return ref("milestone", f"milestone_{mid}", slug, f"pointman://project/{project_key}?milestone={mid}"
               if project_key else "")


def sprint(project_key: str | None, sid: int, name: str) -> dict:
    return ref("sprint", f"sprint_{sid}", name, f"pointman://project/{project_key}?sprint={sid}" if project_key else "")


def label(project_key: str | None, name: str) -> dict:
    return ref("label", f"{project_key}/{name}" if project_key else name, name,
               f"pointman://project/{project_key}?label={quote(name, safe='')}" if project_key else "")
