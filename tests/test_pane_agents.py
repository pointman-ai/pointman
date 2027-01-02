"""Agents drive panes (pane_agents.py, docs/dev/panes.md; MB-344): an agent opens, moves and closes panes
in the layout of the person it's working for, by AgentPaneService's calls (TYPES-14), by default and for nobody
else; places are addresses (w1:t2:p3)."""

import json
import re

import pytest
from google.protobuf import json_format

from messageboard.server import board, db, pane_agents
from messageboard.typed.panes import Layout, windows_dict
from tests.test_board import call, channel_id, env, line  # noqa: F401  (env is a fixture)
from tests.test_server import make_token

T = lambda n: {"pane": {"kind": "channel", "channel": n}}   # noqa: E731


def layout(*tabs, front=0):
    return {"windows": [{"tabs": [{"title": f"Tab {i + 1}", "root": r} for i, r in enumerate(tabs)], "tab": front}]}


def test_addresses_name_window_tab_and_pane_in_reading_order():
    lay = layout({"split": "h", "children": [T("ch_1"), {"split": "v", "children": [T("ch_2"), T("ch_3")]}]},
                 T("ch_9"), front=1)
    assert pane_agents.resolve(lay, "w1:t1:p3") == (0, 0, "1.1")
    assert pane_agents.resolve(lay, "t1:p2") == (0, 0, "1.0")
    assert pane_agents.resolve(lay, "p1") == (0, 1, "")              # the front tab
    assert pane_agents.resolve(lay, "t2") == (0, 1, None)            # a whole tab
    assert [x["address"] for x in pane_agents.places(lay)] == ["w1:t1:p1", "w1:t1:p2", "w1:t1:p3", "w1:t2:p1"]
    for bad in ("w2:p1", "t3", "t1:p4", "p0", "x1", "", "w1:t1:p1:p2"):
        with pytest.raises(pane_agents.Refused):
            pane_agents.resolve(lay, bad)


def test_panes_go_beside_one_another_and_splits_tidy_themselves():
    root = {"split": "h", "children": [T("ch_1"), T("ch_2")]}
    beside = pane_agents.insert(root, {"kind": "project", "project": "MB"}, "0", split="h")       # same way: joins the split
    assert [p.get("channel") or p["kind"] for _, p in pane_agents.tree_panes(beside)] == ["ch_1", "project", "ch_2"]
    under = pane_agents.insert(root, {"kind": "project", "project": "MB"}, "1", split="v")        # across: a new split there
    assert under["children"][1] == {"split": "v", "children": [T("ch_2"), {"pane": {"kind": "project", "project": "MB"}}]}
    left, taken = pane_agents.remove(under, "1.1")
    assert taken == {"kind": "project", "project": "MB"} and left == root                         # the one-pane split went
    only, taken = pane_agents.remove(T("ch_1"), "")
    assert only is None and taken["channel"] == "ch_1"


@pytest.fixture
def woken(env):
    """@scene at work for James: a run his post woke, in a channel; his project MB, whose board it opens."""
    c, james = env["client"], env["james"]
    r = c.post("/v1/workspaces/ws_1/projects", headers=james, json={"project": {"key": "MB", "work": {"title": "Message Board"}}})
    assert r.status_code == 201, r.text
    conn = db.connect(env["data"] / "board.db")
    ids = {h: conn.execute("SELECT id FROM members WHERE handle = ?", (h,)).fetchone()[0] for h in ("james", "scene")}
    general = int(channel_id(c, james, "general"))
    root = board.post(conn, general, ids["james"], "@scene show me PR 42")
    conn.execute("""INSERT INTO agent_runs (member_id, channel_id, trigger_message_id, status, started_at)
                    VALUES (?, ?, ?, 'running', ?)""", (ids["scene"], general, root, db.now()))
    return {**env, "conn": conn, "ids": ids, "root": root, "general": general}


def saved(env):
    """GetPaneLayout: James's layout's version and windows (panes.proto's)."""
    r = env["client"].get("/v1/workspaces/ws_1/layout", headers=env["james"])
    assert r.status_code == 200, r.text
    return r.json()["layout"].get("version", 0), r.json()["layout"].get("windows")


def version_of(c, headers) -> int:
    return c.get("/v1/workspaces/ws_1/layout", headers=headers).json()["layout"].get("version", 0)


def placed(text: str) -> dict[str, dict]:
    """read_pane_layout's answer (typed/text.py's view of ReadPaneLayoutResponse): each PlacedPane's fields by its
    address, `pane` and `state` as their JSON, a shell's `open`, `driver` and `mode` beside them."""
    out, at, depth = {}, None, 0
    for ln in text.splitlines():
        if m := re.match(r"^( *)- address: (.+)$", ln):
            at, depth = m.group(2), len(m.group(1))
            out[at] = {}
        elif at is not None and (m := re.match(r"^( *)(\w+):(?: (.*))?$", ln)) and len(m.group(1)) > depth:
            key, value = m.group(2), m.group(3) or ""
            out[at][key] = json.loads(value) if key in ("pane", "state") else value
        else:
            at = None
    return out


def kept(windows: list[dict]) -> dict:
    """Typed windows as core keeps a layout, the form pane_agents reads (typed/panes.py's windows_dict)."""
    return {"windows": windows_dict([json_format.ParseDict(w, Layout.Window()) for w in windows])}


def test_an_agent_arranges_the_panes_of_the_person_it_works_for(woken):
    c, james, scene = woken["client"], woken["james"], woken["scene"]
    ch = f"ch_{woken['general']}"
    c.patch("/v1/workspaces/ws_1/layout", headers=james, json={"version": 0, "windows": layout(T(ch))["windows"]})
    text, err = call(c, scene, "open_pane", extension="github", open="view",
                     target={"url": "https://github.com/pointman-ai/pointman/pull/42"})
    assert not err and line(text, "address") == "w1:t1:p2", text           # beside the channel it works in
    assert line(text, "person").startswith("@james ("), text
    version, windows = saved(woken)
    gh = windows[0]["tabs"][0]["root"]["split"]["children"][1]["pane"]
    assert version == 2 and gh == {"extension": "github", "open": "view", "opened_by": "scene",
                                   "target": {"url": "https://github.com/pointman-ai/pointman/pull/42"}}
    text, err = call(c, scene, "open_pane", terminal_of="@scene", at="w1:t1:p2", split="v")
    assert not err and line(text, "address") == "w1:t1:p3", text
    text, err = call(c, scene, "open_pane", project="MB", new_tab="Board")
    assert not err and line(text, "address") == "w1:t2:p1", text
    text, err = call(c, scene, "read_pane_layout")
    assert not err, text
    panes = placed(text)
    assert list(panes) == ["w1:t1:p1", "w1:t1:p2", "w1:t1:p3", "w1:t2:p1"], text
    assert panes["w1:t1:p1"]["pane"] == {"kind": "channel", "channel": ch}
    assert panes["w1:t1:p2"]["pane"] == {"extension": "github", "open": "view",
                                         "target": {"url": "https://github.com/pointman-ai/pointman/pull/42"}}
    assert panes["w1:t1:p3"]["pane"] == {"kind": "terminal", "terminal": {"kind": "session", "handle": "scene"}}
    board_pane = panes["w1:t2:p1"]
    assert (board_pane["tab"], board_pane["front"], board_pane["pane"]) == ("Board", "true",
                                                                           {"kind": "project", "project": "MB"})
    assert board_pane["opened_by"].startswith("@scene (") and "PR 42" not in text     # never what's in a pane
    text, err = call(c, scene, "move_pane", address="w1:t1:p3", to="t2")   # the terminal into the board's tab
    assert not err, text
    _, windows = saved(woken)
    assert [x["address"] + " " + (x.get("kind") or x.get("extension")) for x in pane_agents.places(kept(windows))] \
        == ["w1:t1:p1 channel", "w1:t1:p2 github", "w1:t2:p1 project", "w1:t2:p2 terminal"]
    text, err = call(c, scene, "close_pane", address="w1:t1:p2")
    assert not err, text
    _, windows = saved(woken)
    assert windows[0]["tabs"][0]["root"] == T(ch)
    text, err = call(c, scene, "close_pane", address="w1:t1:p9")
    assert err and "no pane 9" in text
    audit = [r[0] for r in woken["conn"].execute("SELECT action FROM audit WHERE action LIKE 'layout.%' ORDER BY id")]
    assert audit == ["layout.opened", "layout.opened", "layout.opened", "layout.moved", "layout.closed"]


def test_an_extension_pane_opens_as_its_catalogue_declares_it(woken):
    """EXT-224: with no pane named, an extension without a view opens its own; a name it doesn't declare is refused
    here, rather than its node refusing it while the person's app waits."""
    from tests.conftest import put_in_catalogue
    from tests.test_ext_commands import TALLY

    put_in_catalogue(woken["data"] / "board.db",
                     {"extension.toml": TALLY + '[[panes]]\nid = "counters"\ntitle = "Counters"\nformat = "blocks"\n'})
    c, james, scene = woken["client"], woken["james"], woken["scene"]
    c.patch("/v1/workspaces/ws_1/layout", headers=james,
            json={"version": 0, "windows": layout(T(f"ch_{woken['general']}"))["windows"]})
    opens = lambda: {x["extension"]: x["open"] for x in pane_agents.places(kept(saved(woken)[1])) if "extension" in x}  # noqa: E731
    text, err = call(c, scene, "open_pane", extension="tally")
    assert not err and opens() == {"tally": "counters"}, text
    text, err = call(c, scene, "open_pane", extension="tally", open="view")
    assert err and "'view' isn't one of tally's panes: counters" in text, text
    text, err = call(c, scene, "open_pane", extension="github")      # not in the catalogue: as asked, its view
    assert not err and opens() == {"tally": "counters", "github": "view"}, text


def test_read_pane_layout_names_the_roadmap(woken):
    """A Project pane on every project's plan reads as the Roadmap, not a project being picked (thread 2141 [16126])."""
    c, james, scene = woken["client"], woken["james"], woken["scene"]
    roadmap = {"pane": {"kind": "project", "roadmap": True}}
    r = c.patch("/v1/workspaces/ws_1/layout", headers=james, json={"version": 0, "windows": layout(roadmap)["windows"]})
    assert r.status_code == 200, r.text
    text, err = call(c, scene, "read_pane_layout")
    assert not err, text
    pane = placed(text)["w1:t1:p1"]                                  # the Roadmap: no project of its own being picked
    assert (pane["tab"], pane["front"], pane["pane"]) == ("Tab 1", "true", {"kind": "project", "roadmap": True}), text


def test_an_agent_opens_one_of_the_apps_lists(woken):
    """The workflows (FLOW-6), your pins, Needs you…: an inbox pane's list, beside the channel; the Inbox has none."""
    c, james, scene = woken["client"], woken["james"], woken["scene"]
    ch = f"ch_{woken['general']}"
    c.patch("/v1/workspaces/ws_1/layout", headers=james, json={"version": 0, "windows": layout(T(ch))["windows"]})
    text, err = call(c, scene, "open_pane", list="workflows")
    assert not err and line(text, "address") == "w1:t1:p2", text
    _, windows = saved(woken)
    assert windows[0]["tabs"][0]["root"]["split"]["children"][1]["pane"] == {
        "kind": "inbox", "list": "workflows", "opened_by": "scene"}
    text, err = call(c, scene, "open_pane", list="inbox", at="w1:t1:p2", split="v")
    assert not err and line(text, "address") == "w1:t1:p3", text
    _, windows = saved(woken)
    assert windows[0]["tabs"][0]["root"]["split"]["children"][1]["split"]["children"][1]["pane"] == {
        "kind": "inbox", "opened_by": "scene"}
    text, err = call(c, scene, "read_pane_layout")
    assert not err, text
    panes = placed(text)
    assert panes["w1:t1:p2"]["pane"] == {"kind": "inbox", "list": "workflows"}, text
    assert panes["w1:t1:p3"]["pane"] == {"kind": "inbox"}, text
    assert all(panes[a]["opened_by"].startswith("@scene (") for a in ("w1:t1:p2", "w1:t1:p3")), text
    version, _ = saved(woken)
    text, err = call(c, scene, "open_pane", list="settings")
    assert err and all(w in text for w in ("inbox", "needs_you", "machines", "usage", "pinned", "workflows", "todos")), text
    assert saved(woken)[0] == version


def test_an_agent_opens_a_web_page_by_its_link(woken):
    """A page an agent made (a Spacesheep page), beside the channel, as the apps' own page pane (thread 6914)."""
    c, james, scene = woken["client"], woken["james"], woken["scene"]
    ch = f"ch_{woken['general']}"
    c.patch("/v1/workspaces/ws_1/layout", headers=james, json={"version": 0, "windows": layout(T(ch))["windows"]})
    text, err = call(c, scene, "open_pane", page="https://spacesheep.dev/@james/explainer")
    assert not err and line(text, "address") == "w1:t1:p2", text
    _, windows = saved(woken)
    assert windows[0]["tabs"][0]["root"]["split"]["children"][1]["pane"] == {
        "kind": "page", "url": "https://spacesheep.dev/@james/explainer", "channel": ch, "opened_by": "scene"}
    text, err = call(c, scene, "open_pane", page="http://spacesheep.dev/@james/explainer")
    assert err and "https://" in text, text
    # James opens links in his browser (app.links.open, thread 5404 [7152]): no page, the link instead
    assert c.patch("/v1/me/config", headers=james, json={"version": 0, "values": {"app.links.open": "browser"}}).status_code == 200
    version, _ = saved(woken)
    text, err = call(c, scene, "open_pane", page="https://spacesheep.dev/@james/explainer")
    assert err and "browser" in text and "post the link" in text, text
    assert saved(woken)[0] == version
    text, err = call(c, scene, "open_pane", project="MB")                    # the rest of his panes as before
    assert not err, text


def test_a_page_opened_again_is_the_pane_it_has_already(woken):
    """MB-1065: an agent opening its page again (after updating it) piled up a pane each time on James's Mac."""
    c, james, scene = woken["client"], woken["james"], woken["scene"]
    ch = f"ch_{woken['general']}"
    c.patch("/v1/workspaces/ws_1/layout", headers=james, json={"version": 0, "windows": layout(T(ch))["windows"]})
    text, err = call(c, scene, "open_pane", page="https://spacesheep.dev/@james/explainer")
    assert not err and line(text, "address") == "w1:t1:p2", text
    version, windows = saved(woken)
    for again in ("https://spacesheep.dev/@james/explainer", "https://spacesheep.dev/@james/explainer/",
                  "https://Spacesheep.dev/@james/explainer#costs"):
        text, err = call(c, scene, "open_pane", page=again, at="w1:t1:p1", split="v")
        assert not err and line(text, "address") == "w1:t1:p2", text
        assert saved(woken) == (version, windows)                       # nothing saved, the pane as it was
    audit = [r[0] for r in woken["conn"].execute("SELECT action FROM audit WHERE action LIKE 'layout.%' ORDER BY id")]
    assert audit == ["layout.opened"] + ["layout.reused"] * 3


def test_an_extension_pane_open_in_any_tab_is_that_pane_and_another_target_is_new(woken):
    """EXT-225: Next shows one panel per extension pane, so the same Draw pane opened again was never seen, and
    closing that one closed the first."""
    c, james, scene = woken["client"], woken["james"], woken["scene"]
    ch = f"ch_{woken['general']}"
    c.patch("/v1/workspaces/ws_1/layout", headers=james, json={"version": 0, "windows": layout(T(ch))["windows"]})
    pr = {"url": "https://github.com/pointman-ai/pointman/pull/42"}
    text, err = call(c, scene, "open_pane", extension="github", open="view", target=pr)
    assert not err and line(text, "address") == "w1:t1:p2" and "already_open" not in text, text
    text, err = call(c, scene, "open_pane", project="MB", new_tab="Board")             # another tab in front
    assert not err, text
    version, windows = saved(woken)
    text, err = call(c, scene, "open_pane", extension="github", open="view", target=pr, at="w1:t2:p1")
    assert not err and line(text, "address") == "w1:t1:p2" and line(text, "already_open") == "true", text
    assert saved(woken) == (version, windows)                                         # nothing added
    text, err = call(c, scene, "open_pane", extension="github", open="view", target={"item": "MB-344"},
                     at="w1:t2:p1")
    assert not err and line(text, "address") == "w1:t2:p2" and "already_open" not in text, text


def test_a_page_with_another_query_is_the_same_page_and_another_page_is_new(woken):
    c, james, scene = woken["client"], woken["james"], woken["scene"]
    ch = f"ch_{woken['general']}"
    c.patch("/v1/workspaces/ws_1/layout", headers=james, json={"version": 0, "windows": layout(T(ch))["windows"]})
    text, err = call(c, scene, "open_pane", page="https://spacesheep.dev/@james/explainer?v=1", new_tab="Pages")
    assert not err and line(text, "address") == "w1:t2:p1", text
    version, windows = saved(woken)
    text, err = call(c, scene, "open_pane", page="https://spacesheep.dev/@james/explainer?v=2")
    assert not err and line(text, "address") == "w1:t2:p1", text      # in its own tab, wherever that is
    assert saved(woken) == (version, windows)
    assert windows[0]["tabs"][1]["root"]["pane"]["url"] == "https://spacesheep.dev/@james/explainer?v=1"
    text, err = call(c, scene, "open_pane", page="https://spacesheep.dev/@james/other?v=1")
    assert not err and saved(woken)[0] == version + 1, text           # another page: a pane of its own


def stale_first_tab(woken) -> str:
    """James's shape (MB-1065): the front tab t2, and a t1 behind it with the channel and a page in it."""
    ch = f"ch_{woken['general']}"
    stale = {"split": {"axis": "AXIS_H", "children": [
        T(ch), {"pane": {"kind": "page", "url": "https://spacesheep.dev/@james/explainer"}}]}}
    r = woken["client"].patch("/v1/workspaces/ws_1/layout", headers=woken["james"],
                              json={"version": 0, "windows": layout(stale, T("ch_9"), front=1)["windows"]})
    assert r.status_code == 200, r.text
    return ch


def test_a_pane_goes_beside_its_channel_only_in_a_front_tab(woken):
    """The apps show only a window's front tab: a pane beside the channel in a tab behind it was never seen."""
    stale_first_tab(woken)
    text, err = call(woken["client"], woken["scene"], "open_pane", project="MB")
    assert not err and line(text, "address") == "w1:t2:p2", text           # the front tab, as with no channel
    _, windows = saved(woken)
    assert len(pane_agents.tree_panes(kept(windows)["windows"][0]["tabs"][0]["root"])) == 2   # t1 as it was


def test_a_page_in_a_tab_behind_is_opened_again_in_front(woken):
    c, scene = woken["client"], woken["scene"]
    stale_first_tab(woken)
    text, err = call(c, scene, "open_pane", page="https://spacesheep.dev/@james/explainer")
    assert not err and line(text, "address") == "w1:t2:p2", text
    version, _ = saved(woken)
    text, err = call(c, scene, "open_pane", page="https://spacesheep.dev/@james/explainer")
    assert not err and line(text, "address") == "w1:t2:p2" and saved(woken)[0] == version, text   # now the front one


def test_a_shell_is_a_request_and_nobody_elses_panes_move(woken):
    c, james, scene = woken["client"], woken["james"], woken["scene"]
    text, err = call(c, scene, "open_pane", extension="github", target={"item": "MB-344"})
    assert not err, text                                                    # with no layout yet: the first pane
    pane = saved(woken)[1][0]["tabs"][0]["root"]["pane"]
    assert pane["extension"] == "github" and pane["opened_by"] == "scene"
    olive = make_token(woken["data"], "olive", "member", "human")             # another person: untouched
    assert version_of(c, olive) == 0
    # off for scene only, then for every agent (their settings: app.panes.blocked, app.panes.agents)
    r = c.patch("/v1/me/config", headers=james, json={"version": 0, "values": {"app.panes.blocked": ["@Scene"]}})
    assert r.json()["config"]["values"]["app.panes.blocked"] == ["@Scene"]   # kept as it came: core reads it leniently
    text, err = call(c, scene, "read_pane_layout")
    assert err and "turned off agents arranging their panes" in text, text
    assert c.patch("/v1/me/config", headers=james, json={"version": 1, "values": {"app.panes.agents": False,
                                                                                   "app.panes.blocked": None}}).status_code == 200
    text, err = call(c, scene, "open_pane", project="MB")
    assert err and "turned off agents arranging their panes" in text, text
    assert c.patch("/v1/me/config", headers=james, json={"version": 2, "values": {"app.panes.agents": None}}).status_code == 200
    # a shell isn't opened by an agent: it's put there as a request James approves on his device
    text, err = call(c, scene, "open_pane", terminal_of="scene", at="p1")
    assert not err, text
    woken["conn"].execute("UPDATE agent_runs SET status = 'done'")
    woken["conn"].execute("UPDATE messages SET created_at = created_at - 7 * 3600")   # James's mention: hours ago
    text, err = call(c, scene, "read_pane_layout")
    assert not err, text                         # no run, recent mention or spawner: the workspace's owner, James
    woken["conn"].execute("UPDATE workspace_members SET role = 'admin' WHERE role = 'owner'")
    text, err = call(c, scene, "read_pane_layout")
    assert err and "nobody whose panes" in text                              # and with no owner, nobody


def test_an_agent_spawned_by_a_person_works_for_them_between_runs(woken):
    conn, c = woken["conn"], woken["client"]
    conn.execute("UPDATE agent_runs SET status = 'done'")
    conn.execute("UPDATE messages SET created_at = created_at - 7 * 3600")       # James's mention of scene: hours ago
    gantt = make_token(woken["data"], "gantt", "member", "agent")
    helper = make_token(woken["data"], "helper", "member", "agent")
    ids = {h: conn.execute("SELECT id FROM members WHERE handle = ?", (h,)).fetchone()[0] for h in ("gantt", "helper")}
    conn.execute("UPDATE members SET spawned_by = ? WHERE id = ?", (woken["ids"]["james"], ids["gantt"]))
    conn.execute("UPDATE members SET spawned_by = ? WHERE id = ?", (ids["gantt"], ids["helper"]))   # gantt's helper
    for who in (gantt, helper):
        text, err = call(c, who, "open_pane", project="MB")
        assert not err and line(text, "person").startswith("@james ("), text
    assert pane_agents.person_for(conn, woken["ids"]["scene"]) == woken["ids"]["james"]     # the workspace's owner


def test_a_layout_an_agent_changed_reaches_the_persons_apps(woken):
    c, james, scene = woken["client"], woken["james"], woken["scene"]
    cursor = c.get("/v1/workspaces/ws_1/events", headers=james).json()["next"]["id"]
    text, err = call(c, scene, "open_pane", extension="linear", open="board", target={"project": "ALA"})
    assert not err, text
    page = c.get(f"/v1/workspaces/ws_1/events?after={cursor}", headers=james).json()
    [e] = [e["layoutUpdated"] for e in page["events"] if "layoutUpdated" in e]
    by = {m["id"]: m["handle"] for m in page["linked"]["members"]}
    assert by[e["layout"]["updatedBy"]["id"]] == "scene"
    assert json.dumps(e["layout"]["windows"]).count('"opened_by": "scene"') == 1
    olive = make_token(woken["data"], "olive", "member", "human")
    theirs = c.get(f"/v1/workspaces/ws_1/events?after={cursor}", headers=olive).json().get("events", [])
    assert not [e for e in theirs if "layoutUpdated" in e]                 # never someone else's


def test_a_session_that_isnt_a_run_works_for_whoever_mentioned_it_last(woken):
    """James, thread 4815 [5539]/[5541]: a resident session (the channel pushed his mention to it, no run)
    was refused as working for nobody. The person who mentioned it last, in the past 6 hours, counts, and
    the workspace's owner after everything else."""
    conn, c, scene = woken["conn"], woken["client"], woken["scene"]
    conn.execute("UPDATE agent_runs SET status = 'done'")                       # no run: only the mention
    assert pane_agents.person_for(conn, woken["ids"]["scene"]) == woken["ids"]["james"]
    text, err = call(c, scene, "read_pane_layout")
    assert not err and line(text, "person").startswith("@james ("), text
    olive = make_token(woken["data"], "olive", "member", "human")
    olive_id = conn.execute("SELECT id FROM members WHERE handle = 'olive'").fetchone()[0]
    general = int(channel_id(c, woken["james"], "general"))
    board.post(conn, general, olive_id, "@scene put my board up")             # the newer mention wins
    assert pane_agents.person_for(conn, woken["ids"]["scene"]) == olive_id
    assert version_of(c, olive) == 0
    bot = make_token(woken["data"], "helper", "member", "agent")                # an agent's mention doesn't count
    helper_id = conn.execute("SELECT id FROM members WHERE handle = 'helper'").fetchone()[0]
    board.post(conn, general, helper_id, "@scene over to you")
    assert pane_agents.person_for(conn, woken["ids"]["scene"]) == olive_id and bot
    conn.execute("UPDATE messages SET created_at = created_at - 7 * 3600")       # all of it hours ago: the owner
    assert pane_agents.person_for(conn, woken["ids"]["scene"]) == woken["ids"]["james"]



def test_a_panes_state_goes_both_ways(woken):
    """Pane state (docs/dev/panes.md, "Pane state"; James, 7347 [7418]): an agent changes where a project pane
    is at, the person's app follows; the app writes where they've moved to, and the agent reads it."""
    c, james, scene = woken["client"], woken["james"], woken["scene"]
    text, err = call(c, scene, "open_pane", project="MB")
    assert not err, text
    text, err = call(c, scene, "set_pane", address="w1:t1:p1", state={"view": "timeline", "item": "MB-388",
                                                                       "filter": {"status": ["In progress"]}})
    assert not err and json.loads(line(text, "state"))["item"] == "MB-388", text
    version, windows = saved(woken)
    pane = windows[0]["tabs"][0]["root"]["pane"]
    assert pane["state"] == {"view": "timeline", "item": "MB-388", "filter": {"status": ["In progress"]}}
    # the person opens another card on the board: their app saves it, and the agent reads where they are
    pane["state"] = {"view": "board", "item": "MB-12"}
    r = c.patch("/v1/workspaces/ws_1/layout", headers=james, json={"version": version, "windows": windows})
    assert r.status_code == 200, r.text
    text, err = call(c, scene, "read_pane_layout")
    assert not err, text
    pane = placed(text)["w1:t1:p1"]
    assert (pane["pane"], pane["state"]) == ({"kind": "project", "project": "MB"}, {"view": "board", "item": "MB-12"})
    # a null clears a field; fields a kind doesn't have, and ill-formed ones, are refused
    text, err = call(c, scene, "set_pane", address="w1:t1:p1", state={"item": None})
    assert not err and saved(woken)[1][0]["tabs"][0]["root"]["pane"]["state"] == {"view": "board"}, text
    for bad in ({"view": "kanban"}, {"item": "mb-1"}, {"colour": "red"}, {"filter": {"owner": "x"}}, {}):
        text, err = call(c, scene, "set_pane", address="w1:t1:p1", state=bad)
        assert err, (bad, text)
    windows = saved(woken)[1]
    windows[0]["tabs"][0]["root"]["pane"]["state"] = {"x": "y" * 5000}
    r = c.patch("/v1/workspaces/ws_1/layout", headers=james, json={"version": saved(woken)[0], "windows": windows})
    assert r.status_code == 400 and "state" in r.text
    audit = woken["conn"].execute("SELECT action FROM audit WHERE action = 'layout.updated'").fetchall()
    assert len(audit) == 2


def test_an_agent_opens_the_traces_list_and_a_channels_trace(woken):
    """MB-1007: core's trace panes, once the Trace extension's: the list (`list="traces"`) and a channel's waterfall
    (`trace`); a layout's trace pane names its channel."""
    c, james, scene = woken["client"], woken["james"], woken["scene"]
    ch = f"ch_{woken['general']}"
    c.patch("/v1/workspaces/ws_1/layout", headers=james, json={"version": 0, "windows": layout(T(ch))["windows"]})
    for kw, pane in (({"list": "traces"}, {"kind": "traces"}), ({"trace": ch}, {"kind": "trace", "channel": ch})):
        text, err = call(c, scene, "open_pane", **kw)
        assert not err, text
        _, windows = saved(woken)
        assert {**pane, "opened_by": "scene"} in [x["pane"] for x in windows[0]["tabs"][0]["root"]["split"]["children"]]
    version, _ = saved(woken)
    r = c.patch("/v1/workspaces/ws_1/layout", headers=james,
                json={"version": version, "windows": layout({"pane": {"kind": "trace"}})["windows"]})
    assert r.status_code == 400 and "a trace pane names its channel" in r.text, r.text
