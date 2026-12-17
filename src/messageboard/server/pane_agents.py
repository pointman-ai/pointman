"""Agents drive panes (docs/dev/panes.md, "Agents drive panes"; James, in review; MB-344): an agent opens,
moves and closes panes in the layout of the person it's working for, by default, and nobody else's.

Whom it works for: the person whose post woke the run it's in; for a session nobody woke, the person
who spawned it (through the agents that spawned it, if one did). A person can turn it off for
themselves, or for one agent (app.panes.agents, app.panes.blocked). The tools change the person's layout in core
(panes.save_layout), which sends `layout.updated` to their apps; a pane an agent put there says so
(`opened_by`), and the app offers an Undo. An agent sees kinds, titles and places, never what's in a
pane, and a shell it asks for is a request the person approves (`ask: true`): a shell needs their
device's signature.

Places are addresses (James, 5179 [5226]): `w1:t2:p3` is window 1, tab 2,
pane 3, counting panes in reading order; `t2:p3` is in the front window, `w2:p3` in window 2's front
tab, `p3` in the front tab, and `t2` (or `w1:t2`) a whole tab.

Each device keeps its own panes, and the agent picks the device (James, thread 7235): an address starts
with it, `iphone:w1:t1:p2`, by a short name made from the device's ("James's iPhone" is `iphone`). With
more than one device the agent has to say which; with one, it's that one. A person with no device yet
has only the shared layout, and its addresses name none.
"""

from __future__ import annotations

import copy
import re
import secrets
from urllib.parse import urlsplit

from . import audit, db, panes

MAX_SPAWN_HOPS = 8
# a session that isn't a run (a resident one, a post pushed to it over the channel) works for the person
# who mentioned it last, this recently (James's test, thread 4815 [5539])
RECENT_MENTION = 6 * 3600
ADDRESS = re.compile(r"^(?:w(\d{1,2}))?:?(?:t(\d{1,2}))?:?(?:p(\d{1,3}))?$")
PLACE = re.compile(r"[wtp]\d{1,3}")
FILLER = {"pointman", "on", "this", "the", "my"}        # the apps' own words in a device's name


class Refused(Exception):
    def __init__(self, message: str):
        super().__init__(message)
        self.message = message


# ---------------------------------------------------------------- whom, and whether


def person_for(conn, agent_id: int) -> int | None:
    """The person an agent is working for now: whoever's post woke its newest run going, else the person
    who mentioned it last in the past 6 hours (a session that isn't a run: the channel pushed the post to
    it), else whoever spawned it (through agents that spawned it), else its workspace's owner. An agent
    always has someone's screen to show things on (James, thread 4815 [5541])."""
    run = conn.execute("""SELECT m.author_id FROM agent_runs r JOIN messages m ON m.id = r.trigger_message_id
                          JOIN members a ON a.id = m.author_id
                          WHERE r.member_id = ? AND r.status IN ('running', 'cancelling') AND a.kind = 'human'
                          ORDER BY r.id DESC LIMIT 1""", (agent_id,)).fetchone()
    if run is not None:
        return run[0]
    mention = conn.execute("""SELECT m.author_id FROM mentions x JOIN messages m ON m.id = x.message_id
                              JOIN members a ON a.id = m.author_id
                              WHERE x.member_id = ? AND a.kind = 'human' AND m.created_at > ?
                              ORDER BY x.message_id DESC LIMIT 1""",
                           (agent_id, db.now() - RECENT_MENTION)).fetchone()
    if mention is not None:
        return mention[0]
    who = agent_id
    for _ in range(MAX_SPAWN_HOPS):
        row = conn.execute("SELECT spawned_by FROM members WHERE id = ?", (who,)).fetchone()
        if row is None or row["spawned_by"] is None:
            break
        who = row["spawned_by"]
        kind = conn.execute("SELECT kind FROM members WHERE id = ?", (who,)).fetchone()
        if kind is not None and kind["kind"] == "human":
            return who
    owner = conn.execute("""SELECT o.member_id FROM workspace_members me
                            JOIN workspace_members o ON o.workspace_id = me.workspace_id AND o.role = 'owner'
                            JOIN members h ON h.id = o.member_id AND h.kind = 'human'
                            WHERE me.member_id = ? ORDER BY me.workspace_id, o.joined_at LIMIT 1""",
                         (agent_id,)).fetchone()
    return owner[0] if owner is not None else None


def allowed(conn, person: int, agent_handle: str) -> bool:
    """Whether the person lets this agent arrange their panes (their settings app.panes.agents and
    app.panes.blocked): yes, unless they turned it off. Core keeps settings as they come (person_config), so
    it reads these two as settings/app.toml says: unset is yes and nobody blocked, a handle with or without
    its @ in any case."""
    from . import person_config

    values = person_config.get(conn, person)["values"]
    if values.get("app.panes.agents", True) is False:
        return False
    blocked = values.get("app.panes.blocked", [])
    names = {h.strip().lstrip("@").lower() for h in blocked if isinstance(h, str)} if isinstance(blocked, list) else set()
    return agent_handle.lower() not in names


def pages_in_panes(conn, person: int) -> bool:
    """Whether the person opens web links in a pane (app.links.open: `pane`, the default) rather than their
    browser, so an agent may show them a web page in one (James, thread 5404 [7152])."""
    from . import person_config

    return person_config.get(conn, person)["values"].get("app.links.open", "pane") != "browser"


# ---------------------------------------------------------------- a tab's tree (paths like "1.0")


def node_at(root: dict, path: str):
    """(the node at a tree path, its parent split, its index there): parent None for the root."""
    node, parent, index = root, None, None
    for part in [p for p in path.split(".") if p != ""]:
        kids = node.get("children") if isinstance(node, dict) else None
        if not isinstance(kids, list) or not part.isdigit() or int(part) >= len(kids):
            raise Refused("that place isn't in the layout any more: read it again")
        node, parent, index = kids[int(part)], node, int(part)
    return node, parent, index


def tree_panes(root: dict | None) -> list[tuple[str, dict]]:
    """(tree path, pane) for each pane, in reading order."""
    out: list[tuple[str, dict]] = []

    def walk(node, path: str) -> None:
        if not isinstance(node, dict):
            return
        if "pane" in node:
            out.append((path, node["pane"]))
        for i, child in enumerate(node.get("children") or []):
            walk(child, f"{path}.{i}" if path else str(i))
    if root:
        walk(root, "")
    return out


def _collapse(root: dict) -> dict:
    """Splits left with one child become that child; empty ones go. A mark on a split that goes passes
    to what's left (move_pane)."""
    if "split" not in root:
        return root
    kids = [_collapse(k) for k in root.get("children") or []]
    kids = [k for k in kids if not ("split" in k and not k.get("children"))]
    if len(kids) == 1:
        return {**kids[0], "__to__": True} if root.get("__to__") else kids[0]
    return {**root, "children": kids}


def insert(root: dict | None, pane: dict, beside: str | None, side: str = "after", split: str = "h") -> dict:
    """The tree with `pane` beside the node at `beside` (in a new split there, or the split it's already in
    when that runs the same way), or beside everything with no place."""
    leaf = {"pane": pane}
    if root is None:
        return leaf
    root = copy.deepcopy(root)
    if beside is None or beside == "":
        return {"split": split, "children": [root, leaf] if side == "after" else [leaf, root]}
    node, parent, index = node_at(root, beside)
    if parent.get("split") == split:
        parent["children"].insert(index + (1 if side == "after" else 0), leaf)
        return root
    parent["children"][index] = {"split": split, "children": [node, leaf] if side == "after" else [leaf, node]}
    return root


def remove(root: dict, path: str) -> tuple[dict | None, dict]:
    """(the tree without the pane at `path`, the pane taken)."""
    root = copy.deepcopy(root)
    node, parent, index = node_at(root, path)
    if "pane" not in node:
        raise Refused("that's a split, not a pane")
    if parent is None:
        return None, node["pane"]
    del parent["children"][index]
    return _collapse(root), node["pane"]


def _marked(root, path: str = "") -> str | None:
    if isinstance(root, dict):
        if root.get("__to__"):
            return path
        for i, child in enumerate(root.get("children") or []):
            found = _marked(child, f"{path}.{i}" if path else str(i))
            if found is not None:
                return found
    return None


def _unmarked(root):
    if isinstance(root, dict):
        root = {k: v for k, v in root.items() if k != "__to__"}
        if "children" in root:
            root["children"] = [_unmarked(c) for c in root["children"]]
    return root


# ---------------------------------------------------------------- addresses


def parse(address: str) -> tuple[int | None, int | None, int | None]:
    """'w1:t2:p3' -> (0, 1, 2), each None when left out."""
    m = ADDRESS.fullmatch((address or "").strip().lower())
    if not m or not any(m.groups()):
        raise Refused(f"{address!r} isn't a place: w1:t2:p3, t2:p3, w2:p3, p3, or a tab (t2)")
    w, t, p = (int(g) - 1 if g else None for g in m.groups())
    if any(x is not None and x < 0 for x in (w, t, p)):
        raise Refused(f"{address!r}: places count from 1")
    return w, t, p


def resolve(layout: dict, address: str) -> tuple[int, int, str | None]:
    """(window index, tab index, the pane's tree path, or None for the whole tab)."""
    w, t, p = parse(address)
    windows = layout["windows"]
    wi = w or 0
    if wi >= len(windows):
        raise Refused(f"there's no window {wi + 1}: they have {len(windows)}")
    tabs = windows[wi]["tabs"]
    ti = t if t is not None else windows[wi].get("tab", 0)
    if ti >= len(tabs):
        raise Refused(f"window {wi + 1} has no tab {ti + 1}: it has {len(tabs)}")
    if p is None:
        return wi, ti, None
    found = tree_panes(tabs[ti]["root"])
    if p >= len(found):
        raise Refused(f"w{wi + 1}:t{ti + 1} has no pane {p + 1}: it has {len(found)}")
    return wi, ti, found[p][0]


def address_of(layout: dict, wi: int, ti: int, path: str, device: dict | None = None) -> str:
    paths = [p for p, _ in tree_panes(layout["windows"][wi]["tabs"][ti]["root"])]
    return f"{device['slug'] + ':' if device else ''}w{wi + 1}:t{ti + 1}:p{paths.index(path) + 1}"


def places(layout: dict | None, device: dict | None = None) -> list[dict]:
    """Every pane, its address (on `device`) and what it is (never what's in it), window by window, tab by
    tab."""
    on = f"{device['slug']}:" if device else ""
    out: list[dict] = []
    for wi, win in enumerate((layout or {}).get("windows") or []):
        for ti, tab in enumerate(win.get("tabs") or []):
            for n, (_, pane) in enumerate(tree_panes(tab.get("root"))):
                what = {k: pane[k] for k in ("kind", "extension", "open", "target", "machine", "channel", "thread",
                                             "terminal", "project", "roadmap", "list", "title", "opened_by", "ref",
                                             "state") if k in pane}
                out.append({"address": f"{on}w{wi + 1}:t{ti + 1}:p{n + 1}", "tab": tab.get("title") or f"Tab {ti + 1}",
                            "front": win.get("tab", 0) == ti, **what})
    return out


# ---------------------------------------------------------------- devices


def slug(name: str) -> str:
    """A device's short name in addresses: its name's words, less an owner's ("James's") and the apps' own
    ("Pointman on this"): "James's iPhone" is `iphone`, "Pointman on this iPad" `ipad`."""
    words = [w for w in re.findall(r"[a-z0-9]+(?:['’][a-z]+)?", name.lower())
             if w not in FILLER and not re.search(r"['’]s$", w)]
    s = "-".join(re.sub(r"['’]", "", w) for w in words)[:24].strip("-") or "device"
    return "d-" + s if PLACE.fullmatch(s) else s


def devices_of(conn, person: int) -> list[dict]:
    """The person's devices, oldest first, each with its `slug` (two alike: the second is `ipad-2`). An old key
    its replacement took the place of isn't one (devices.replace), nor is a machine's own key: it has no app
    to show panes or read settings."""
    out, seen = [], {}
    for r in conn.execute("""SELECT id, name, token_id, share_panes, kind FROM devices
                             WHERE member_id = ? AND replaced_by IS NULL AND kind <> 'machine' ORDER BY id""",
                          (person,)):
        d, base = dict(r), slug(r["name"])
        seen[base] = seen.get(base, 0) + 1
        out.append({**d, "slug": base if seen[base] == 1 else f"{base}-{seen[base]}"})
    return out


def split(address: str) -> tuple[str | None, str]:
    """('iphone', 'w1:t1:p2') from 'iphone:w1:t1:p2'; (None, the address) when it starts with a place."""
    address = (address or "").strip()
    head, sep, rest = address.partition(":")
    if sep and not PLACE.fullmatch(head.lower()):
        return head.lower(), rest
    return None, address


def listing(devices: list[dict], open_now=()) -> str:
    return ", ".join(f"{d['slug']} ({d['name']}{', open now' if d['token_id'] in open_now else ''})" for d in devices)


def pick(devices: list[dict], name: str | None, open_now=()) -> dict | None:
    """The device an agent named (its short name, its name or its id), or the person's only one; None when
    they have none (the shared layout). Refused, with their devices, when they have several and it named
    none, or one that isn't theirs."""
    if name is None:
        if len(devices) > 1:
            raise Refused(f"they have {len(devices)} devices, each with its own panes: say which with device= "
                          f"({listing(devices, open_now)})")
        return devices[0] if devices else None
    n = name.strip().lower()
    for d in devices:
        if n in (d["slug"], d["name"].lower(), f"dev_{d['id']}"):
            return d
    if not devices:
        raise Refused(f"they have no devices yet, only the panes every app of theirs shares: leave {name!r} out")
    raise Refused(f"{name!r} isn't one of their devices: {listing(devices, open_now)}")


def on_device(devices: list[dict], device: str | None, *addresses: str | None,
              open_now=()) -> tuple[dict | None, list[str | None]]:
    """(the device the agent means, its addresses without it): the one it named with `device=` or at the
    start of its addresses, all the same one."""
    names, places = [device] if device else [], []
    for a in addresses:
        d, place = split(a) if a is not None else (None, None)
        names += [d] if d else []
        places.append(place)
    chosen = [pick(devices, n, open_now) for n in names] or [pick(devices, None, open_now)]
    if len({d["id"] if d else None for d in chosen}) > 1:
        raise Refused("those are on different devices: a pane moves only within one device's panes (close it "
                      "there and open it on the other)")
    return chosen[0], places


# ---------------------------------------------------------------- what the tools do


def workspace_for(conn, agent_id: int, person: int) -> int | None:
    row = conn.execute("""SELECT workspace_id FROM workspace_members WHERE member_id = ? AND workspace_id IN
                          (SELECT workspace_id FROM workspace_members WHERE member_id = ?) ORDER BY workspace_id
                          LIMIT 1""", (person, agent_id)).fetchone()
    return row[0] if row else None


def working_in(conn, agent_id: int) -> str | None:
    """The channel of the agent's newest run going, as layouts name channels."""
    row = conn.execute("""SELECT channel_id FROM agent_runs WHERE member_id = ? AND status IN ('running', 'cancelling')
                          AND channel_id IS NOT NULL ORDER BY id DESC LIMIT 1""", (agent_id,)).fetchone()
    return f"ch_{row[0]}" if row else None


def current(conn, person: int, workspace_id: int, device: dict | None = None) -> tuple[int, dict]:
    """(version, layout) on the device (the shared one for none): an empty one (a window with an empty tab)
    when none was saved."""
    row = panes.layout_of(conn, person, workspace_id, device)
    if row is None:
        return 0, {"windows": [{"tabs": [{"title": "Panes", "root": None}], "tab": 0}]}
    return row["version"], db.loads(row["layout"], {})


def _save(conn, person: int, workspace_id: int, version: int, layout: dict, agent, what: str, detail: dict,
          device: dict | None) -> int:
    for win in layout["windows"]:
        win["tabs"] = [t for t in win["tabs"] if t.get("root")] or win["tabs"][:1]
        win["tab"] = min(win.get("tab", 0), len(win["tabs"]) - 1)
    if not any(t.get("root") for w in layout["windows"] for t in w["tabs"]):
        raise Refused("that would leave them no panes at all")
    layout["windows"] = [w for w in layout["windows"] if any(t.get("root") for t in w["tabs"])]
    new, _ = panes.save_layout(conn, member_id=person, workspace_id=workspace_id, version=version, layout=layout,
                               by=agent.member_id, device=device)
    _audit(conn, person, workspace_id, agent, what, detail, device)
    return new


def _audit(conn, person: int, workspace_id: int, agent, what: str, detail: dict, device: dict | None) -> None:
    audit.record(conn, agent.member_id, f"layout.{what}", f"mem_{person}",
                 {**detail, **({"device": device["slug"]} if device else {})},
                 token_id=getattr(agent, "token_id", None), token_kind=getattr(agent, "token_kind", None),
                 workspace_id=workspace_id)


def _front_panes(layout: dict):
    """(window, tab, path, pane) for each pane in each window's front tab: the apps show only those, so a
    pane beside one in a back tab would never be seen (MB-1065)."""
    for wi, win in enumerate(layout["windows"]):
        ti = min(win.get("tab", 0), len(win["tabs"]) - 1)
        for path, pane in tree_panes(win["tabs"][ti].get("root")):
            yield wi, ti, path, pane


def _channel_place(layout: dict, channel: str | None) -> tuple[int, int, str] | None:
    if not channel:
        return None
    for wi, ti, path, pane in _front_panes(layout):
        # (a channel panel with a thread open has its `thread`: the channel itself is the one without)
        if pane.get("kind") == "channel" and _channel_ref(pane.get("channel")) == channel and "thread" not in pane:
            return wi, ti, path
    return None


def _channel_ref(value) -> str | None:
    """A channel pane's `channel` as ch_N: the apps write ch_N; a layout moved from before MB-821 may have N."""
    return f"ch_{value}" if type(value) is int else value if isinstance(value, str) else None


def _page_key(url) -> tuple | None:
    """A page's link less its query, fragment and a trailing /: an agent's page opened again, say after it
    changed, with ?v=2 or #part is the same page (MB-1065)."""
    if not isinstance(url, str):
        return None
    s = urlsplit(url.strip())
    return s.scheme.lower(), s.netloc.lower(), s.path.rstrip("/")


def _page_place(layout: dict, url) -> tuple[int, int, str] | None:
    """Where a page pane with this page is open in a front tab (the first in reading order), if one is."""
    if (key := _page_key(url)) is None:
        return None
    return next(((wi, ti, path) for wi, ti, path, pane in _front_panes(layout)
                 if pane.get("kind") == "page" and _page_key(pane.get("url")) == key), None)


def _extension_place(layout: dict, spec: dict) -> tuple[int, int, str] | None:
    """Where the same extension pane is open in any tab, if it is: its extension, open, target and machine, as the
    apps tell one from another (Next's next_panes::one::same_spec)."""
    def what(p: dict) -> list:
        return [p.get(k) or None for k in ("extension", "open", "target", "machine")]
    if not spec.get("extension"):
        return None
    return next(((wi, ti, path) for wi, win in enumerate(layout["windows"]) for ti, tab in enumerate(win["tabs"])
                 for path, pane in tree_panes(tab.get("root")) if what(pane) == what(spec)), None)


def open_pane(conn, agent, person: int, workspace_id: int, *, pane: dict, at: str | None = None,
              channel: str | None = None, split: str = "h", tab: str | None = None,
              device: dict | None = None) -> tuple[int, str, bool]:
    """Puts a pane in the person's layout on `device`: in a new tab called `tab`; else beside `at` (a pane,
    or into a whole tab); else beside `channel` (ch_N), the one the agent is working in; else beside everything in
    the front tab. (new version, its address, False). A page that's open already in a front tab, or an extension's
    pane open in any tab, is that pane, left as it is: (the version, its address, True), nothing saved (MB-1065: the
    same pages opened again piled up; EXT-225: the apps show one panel per extension pane, so a second was never
    seen, and closing it closed the first)."""
    pane = {**pane, "opened_by": agent.handle}
    if pane.get("kind") == "terminal" and (pane.get("terminal") or {}).get("kind") == "shell":
        # the app opens it at once, signed by its device, with the agent let type in it (agent-terminals.md;
        # James, 1018 [7321]: no checks beyond joining the network); `ref` is how its typing finds it
        pane["terminal"] = {**pane["terminal"], "driver": agent.handle}
        pane["ref"] = secrets.token_urlsafe(12)
    version, layout = current(conn, person, workspace_id, device)
    found = _page_place(layout, pane.get("url")) if pane.get("kind") == "page" else _extension_place(layout, pane)
    if found is not None:
        _audit(conn, person, workspace_id, agent, "reused", {"pane": _label(pane)}, device)
        return version, address_of(layout, *found, device), True
    layout = copy.deepcopy(layout)
    if tab is not None:
        win = layout["windows"][0]
        win["tabs"].append({"title": tab[:100] or "Tab", "root": {"pane": pane}})
        win["tab"] = len(win["tabs"]) - 1
        wi, ti, path = 0, len(win["tabs"]) - 1, ""
    else:
        if at:
            wi, ti, beside = resolve(layout, at)
        elif (found := _channel_place(layout, channel)) is not None:
            wi, ti, beside = found
        else:
            wi, ti, beside = 0, layout["windows"][0].get("tab", 0), None
        t = layout["windows"][wi]["tabs"][ti]
        t["root"] = insert(t.get("root"), pane, beside, split=split)
        path = next(p for p, x in reversed(tree_panes(t["root"])) if x is pane or x == pane)
    new = _save(conn, person, workspace_id, version, layout, agent, "opened", {"pane": _label(pane)}, device)
    return new, address_of(layout, wi, ti, path, device), False


def close_pane(conn, agent, person: int, workspace_id: int, address: str, device: dict | None = None) -> int:
    version, layout = current(conn, person, workspace_id, device)
    layout = copy.deepcopy(layout)
    wi, ti, path = resolve(layout, address)
    if path is None:
        raise Refused("name a pane (w1:t2:p3), not a tab")
    t = layout["windows"][wi]["tabs"][ti]
    t["root"], taken = remove(t["root"], path)
    return _save(conn, person, workspace_id, version, layout, agent, "closed", {"pane": _label(taken)}, device)


def move_pane(conn, agent, person: int, workspace_id: int, address: str, to: str, split: str = "h",
              device: dict | None = None) -> int:
    """Moves a pane beside another (`to` a pane), or into a tab (`to` a tab), on one device."""
    version, layout = current(conn, person, workspace_id, device)
    layout = copy.deepcopy(layout)
    wi, ti, path = resolve(layout, address)
    if path is None:
        raise Refused("name the pane to move (w1:t2:p3)")
    twi, tti, beside = resolve(layout, to)
    if (wi, ti) == (twi, tti) and beside is not None and (beside == path or beside.startswith(path + ".")):
        raise Refused("a pane can't go beside itself")
    target_tab = layout["windows"][twi]["tabs"][tti]
    if beside is not None:
        node_at(target_tab["root"], beside)[0]["__to__"] = True
    source = layout["windows"][wi]["tabs"][ti]
    source["root"], taken = remove(source["root"], path)
    root = target_tab.get("root")
    to_path = _marked(root) if (beside is not None and root is not None) else None
    target_tab["root"] = insert(_unmarked(root) if root else None, taken, to_path, split=split)
    return _save(conn, person, workspace_id, version, layout, agent, "moved", {"pane": _label(taken), "to": to},
                 device)


def set_pane(conn, agent, person: int, workspace_id: int, address: str, state: dict,
             device: dict | None = None) -> tuple[int, dict]:
    """Merges `state` into a pane's (a field set to None goes) on one device, as the person's app does when
    they change where it's at (docs/dev/panes.md, "Pane state"): (new version, the pane's state now)."""
    if not isinstance(state, dict) or not state:
        raise Refused("state: what to change, like {\"view\": \"timeline\", \"item\": \"MB-12\"}")
    version, layout = current(conn, person, workspace_id, device)
    layout = copy.deepcopy(layout)
    wi, ti, path = resolve(layout, address)
    if path is None:
        raise Refused("name a pane (w1:t2:p3), not a tab")
    pane = node_at(layout["windows"][wi]["tabs"][ti]["root"], path)[0]["pane"]
    merged = {k: v for k, v in {**(pane.get("state") or {}), **state}.items() if v is not None}
    try:
        panes.check_state(pane.get("kind"), merged)
    except panes.Refused as e:
        raise Refused(e.message.removeprefix("layout: ")) from None
    if merged:
        pane["state"] = merged
    else:
        pane.pop("state", None)
    new = _save(conn, person, workspace_id, version, layout, agent, "updated",
                {"pane": _label(pane), "fields": sorted(state)}, device)
    return new, merged


def pane_at(conn, person: int, workspace_id: int, address: str, device: dict | None = None) -> dict:
    """The pane at an address in the person's layout on `device` (read_pane_layout's, without the device)."""
    _, layout = current(conn, person, workspace_id, device)
    wi, ti, path = resolve(layout, address)
    if path is None:
        raise Refused("name a pane (w1:t2:p3), not a tab")
    return node_at(layout["windows"][wi]["tabs"][ti]["root"], path)[0]["pane"]


def _label(pane: dict) -> str:
    if pane.get("extension"):
        return f"{pane['extension']}:{pane.get('open')}"
    return str(pane.get("kind") or "pane")
