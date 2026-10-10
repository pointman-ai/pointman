"""A person's settings (MB-364/365; James, thread 4841 [5626]): dotted keys checked against a schema, the same
on every device of theirs, told to their apps (`config.updated`) and kept by the nodes of the machines they
approved (~/.config/pointman/app.toml)."""

import time

from messageboard.server import db

from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_server import make_token

ON_EXIT = "app.panes.terminal.on_exit"


def test_the_schema_says_what_each_setting_takes(env):  # noqa: F811
    c, james = env["client"], env["james"]
    keys = {k["key"]: k for k in c.get("/v1/config/schema", headers=james).json()["keys"]}
    assert keys[ON_EXIT]["type"] == "enum" and keys[ON_EXIT]["values"] == ["close", "retry"]
    assert keys[ON_EXIT]["default"] == "close" and keys[ON_EXIT]["doc"]               # James, 4841 [5634]
    assert keys["app.panes.agents"] == {**keys["app.panes.agents"], "type": "bool", "default": True}
    assert keys["app.panes.blocked"] == {**keys["app.panes.blocked"], "type": "handles", "default": []}
    assert keys["app.panes.bar"]["values"] == ["always", "hover", "hidden"] and keys["app.panes.bar"]["default"] == "hover"
    assert c.get("/v1/config/schema", headers=env["mac"]).status_code == 200      # a node renders app.toml from it


def test_settings_are_set_checked_versioned_and_reach_only_their_own_apps(env):  # noqa: F811
    c, james = env["client"], env["james"]
    first = c.get("/v1/me/config", headers=james).json()
    assert first["version"] == 0 and first["values"][ON_EXIT] == "close" and first["set"] == []
    cursor = c.get("/v1/workspaces/ws_1/events", headers=james).json()["next"]
    r = c.put("/v1/me/config", headers=james, json={"version": 0, "values": {ON_EXIT: "retry"}})
    assert r.status_code == 200, r.text
    assert r.json()["version"] == 1 and r.json()["values"][ON_EXIT] == "retry" and r.json()["set"] == [ON_EXIT]
    assert r.json()["updated_by"] == "james"
    # another device with the old version: 409, with what's there now
    stale = c.put("/v1/me/config", headers=james, json={"version": 0, "values": {ON_EXIT: "close"}})
    assert stale.status_code == 409 and stale.json()["error"]["current"]["values"][ON_EXIT] == "retry"
    # no such setting, or a value it doesn't take
    for bad in ({"app.panes.nope": 1}, {ON_EXIT: "explode"}, {"app.panes.agents": "yes"}, {},
                {"app.panes.blocked": "scene"}, {"app.panes.blocked": [1]}):
        r = c.put("/v1/me/config", headers=james, json={"version": 1, "values": bad})
        assert r.status_code == 400, (bad, r.text)
    events = c.get(f"/v1/workspaces/ws_1/events?after={cursor}", headers=james).json()["items"]
    [e] = [e for e in events if e["type"] == "config.updated"]
    assert e["config"]["values"][ON_EXIT] == "retry" and e["post_id"] is None
    olive = make_token(env["data"], "olive", "member", "human")
    theirs = c.get(f"/v1/workspaces/ws_1/events?after={cursor}", headers=olive).json()["items"]
    assert not [e for e in theirs if e["type"] == "config.updated"]
    assert c.get("/v1/me/config", headers=olive).json()["values"][ON_EXIT] == "close"      # theirs are their own
    # null: back to the default
    r = c.put("/v1/me/config", headers=james, json={"version": 1, "values": {ON_EXIT: None}})
    assert r.json()["values"][ON_EXIT] == "close" and r.json()["set"] == [] and r.json()["version"] == 2
    conn = db.connect(env["data"] / "board.db")
    assert [row[0] for row in conn.execute("SELECT action FROM audit WHERE action = 'config.set'")] == ["config.set"] * 2


def test_the_panes_switch_is_two_settings_and_the_old_route_is_gone(env):  # noqa: F811
    """James, 4841 [5634]: a full switch, no old routes: /v1/me/panes is gone."""
    from messageboard.server import pane_agents

    c, james = env["client"], env["james"]
    assert c.get("/v1/me/panes", headers=james).status_code == 404
    conn = db.connect(env["data"] / "board.db")
    me = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    assert pane_agents.allowed(conn, me, "scene")
    r = c.put("/v1/me/config", headers=james, json={"version": 0, "values": {"app.panes.blocked": ["@Scene", " "]}})
    assert r.json()["values"]["app.panes.blocked"] == ["scene"]
    assert not pane_agents.allowed(conn, me, "scene") and pane_agents.allowed(conn, me, "loupe")
    c.put("/v1/me/config", headers=james, json={"version": 1, "values": {"app.panes.agents": False}})
    assert not pane_agents.allowed(conn, me, "loupe")


def test_a_node_keeps_the_settings_of_who_approved_its_machine(env):  # noqa: F811
    c, james, mac = env["client"], env["james"], env["mac"]
    assert c.get("/v1/node/config", headers=mac).status_code == 404       # not bound to a machine yet
    assert c.get("/v1/node/config", headers=james).status_code == 403     # a person's token isn't a node's
    conn = db.connect(env["data"] / "board.db")
    token_id = conn.execute("SELECT id FROM tokens WHERE name = 'mac'").fetchone()[0]
    conn.execute("INSERT INTO node_machines (token_id, machine, bound_at) VALUES (?, 'studio', ?)",
                 (token_id, time.time()))
    conn.execute("""INSERT INTO machine_keys (machine, public_key, token_name, updated_at)
                    VALUES ('studio', 'k', 'mac', ?)""", (time.time(),))
    owner = conn.execute("""SELECT m.handle FROM workspace_members w JOIN members m ON m.id = w.member_id
                            WHERE w.role = 'owner' AND m.kind = 'human' ORDER BY w.joined_at""").fetchone()
    conn.execute("UPDATE machine_keys SET approved_key = public_key, approved_token_name = token_name, approved_by = 'mac' WHERE machine = 'studio'")
    got = c.get("/v1/node/config", headers=mac)                       # an agent approved it: the workspace's owner's
    assert got.status_code == 200 and (owner is None or got.json()["version"] == 0), got.text
    conn.execute("UPDATE machine_keys SET approved_key = public_key, approved_token_name = token_name, approved_by = 'james' WHERE machine = 'studio'")
    assert c.get("/v1/node/config", headers=mac).json()["values"][ON_EXIT] == "close"
    r = c.put("/v1/node/config", headers=mac, json={"version": 0, "values": {ON_EXIT: "retry"}})   # app.toml edited
    assert r.status_code == 200 and r.json()["updated_by"] == "james"
    assert c.get("/v1/me/config", headers=james).json()["values"][ON_EXIT] == "retry"


def test_the_old_panes_switch_rows_move_into_the_settings_once(env):  # noqa: F811
    """pg.SCHEMA copies pane_settings into person_config, then drops it (James, 4841 [5634])."""
    from messageboard.server import pane_agents, pg

    conn = db.connect(env["data"] / "board.db")
    me = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    conn.execute("""CREATE TABLE pane_settings (member_id bigint PRIMARY KEY, agents integer NOT NULL DEFAULT 1,
                                                blocked text NOT NULL DEFAULT '[]', updated_at double precision NOT NULL)""")
    conn.execute("INSERT INTO pane_settings VALUES (?, 1, '[\"scene\"]', ?)", (me, time.time()))
    move = pg.SCHEMA[pg.SCHEMA.index("DO $$ BEGIN\n    IF to_regclass('pane_settings')"):]
    conn.execute(move[:move.index("END $$;") + len("END $$;")])
    got = env["client"].get("/v1/me/config", headers=env["james"]).json()
    assert got["values"]["app.panes.blocked"] == ["scene"] and got["values"]["app.panes.agents"] is True
    assert not pane_agents.allowed(conn, me, "scene")
    assert conn.execute("SELECT to_regclass('pane_settings')").fetchone()[0] is None


def test_pane_opacity_and_the_terminals_theme(env):  # noqa: F811
    """James, thread 5827 [6494]: panes the theme shows through, and terminals in a theme of their own."""
    c, james = env["client"], env["james"]
    keys = {k["key"]: k for k in c.get("/v1/config/schema", headers=james).json()["keys"]}
    for key in ("app.panes.opacity", "app.panes.terminal.opacity"):
        assert keys[key]["type"] == "number" and keys[key]["default"] == 1.0
        assert (keys[key]["min"], keys[key]["max"]) == (0.1, 1.0)
    assert keys["app.panes.terminal.theme"]["type"] == "theme" and keys["app.panes.terminal.theme"]["default"] == "auto"
    values = c.get("/v1/me/config", headers=james).json()["values"]
    assert values["app.panes.opacity"] == 1.0 and values["app.panes.terminal.theme"] == "auto"

    # numbers in range, whole ones taken as numbers; a built-in theme, then back to auto with null
    r = c.put("/v1/me/config", headers=james, json={"version": 0, "values": {
        "app.panes.terminal.opacity": 0.6, "app.panes.opacity": 1, "app.panes.terminal.theme": "miami"}})
    assert r.status_code == 200, r.text
    got = r.json()["values"]
    assert got["app.panes.terminal.opacity"] == 0.6 and got["app.panes.opacity"] == 1.0
    assert got["app.panes.terminal.theme"] == "miami"
    v = r.json()["version"]
    for bad in ({"app.panes.opacity": 0.05}, {"app.panes.opacity": 1.5}, {"app.panes.opacity": True},
                {"app.panes.opacity": "0.5"}, {"app.panes.terminal.theme": "Miami!"},
                {"app.panes.terminal.theme": "nowhere"}, {"app.panes.terminal.theme": 3}):
        r = c.put("/v1/me/config", headers=james, json={"version": v, "values": bad})
        assert r.status_code == 400, (bad, r.text)
    assert "no theme called nowhere" in c.put("/v1/me/config", headers=james, json={
        "version": v, "values": {"app.panes.terminal.theme": "nowhere"}}).json()["error"]["message"]

    # one of your own themes is one a terminal can wear
    mine = (open("themes/outrun.toml").read().replace('id = "outrun"', 'id = "neon"'))
    assert c.put("/v1/me/themes/neon", headers=james, json={"version": 0, "toml": mine}).status_code == 200
    r = c.put("/v1/me/config", headers=james, json={"version": v, "values": {"app.panes.terminal.theme": "neon"}})
    assert r.status_code == 200 and r.json()["values"]["app.panes.terminal.theme"] == "neon"
    r = c.put("/v1/me/config", headers=james, json={"version": r.json()["version"],
                                                     "values": {"app.panes.terminal.theme": None}})
    assert r.json()["values"]["app.panes.terminal.theme"] == "auto"



def test_the_vignette(env):  # noqa: F811
    """James, thread 649 [6942]: the background fades to black toward the window's edges, off until set."""
    c, james = env["client"], env["james"]
    key = {k["key"]: k for k in c.get("/v1/config/schema", headers=james).json()["keys"]}["app.vignette"]
    assert key["type"] == "number" and key["default"] == 0.0 and (key["min"], key["max"]) == (0.0, 1.0)
    assert c.get("/v1/me/config", headers=james).json()["values"]["app.vignette"] == 0.0

    r = c.put("/v1/me/config", headers=james, json={"version": 0, "values": {"app.vignette": 0.7}})
    assert r.status_code == 200, r.text
    assert r.json()["values"]["app.vignette"] == 0.7
    v = r.json()["version"]
    for ok in (0, 1):                                   # both ends, whole numbers taken as numbers
        r = c.put("/v1/me/config", headers=james, json={"version": v, "values": {"app.vignette": ok}})
        assert r.status_code == 200 and r.json()["values"]["app.vignette"] == float(ok), r.text
        v = r.json()["version"]
    for bad in (-0.1, 1.01, True, "0.5", [0.5]):
        r = c.put("/v1/me/config", headers=james, json={"version": v, "values": {"app.vignette": bad}})
        assert r.status_code == 400, (bad, r.text)
    assert "a number from 0 to 1" in c.put("/v1/me/config", headers=james, json={
        "version": v, "values": {"app.vignette": 2}}).json()["error"]["message"]


def test_every_app_key_is_a_setting_from_keys_toml(env):  # noqa: F811
    """James, thread 5827 [6735]: each action in keys/keys.toml is `app.keys.<id>`, its keys as today's by
    default, kept canonical, and a key does one thing."""
    import tomllib

    from messageboard.server import keybindings

    c, james = env["client"], env["james"]
    actions = tomllib.loads(open("keys/keys.toml").read())["action"]
    schema = {k["key"]: k for k in c.get("/v1/config/schema", headers=james).json()["keys"]}
    for a in actions:
        k = schema[f"app.keys.{a['id']}"]
        assert k["type"] == "keys" and k["default"] == a["keys"] and a["name"] in k["doc"]
        alone = keybindings.place(a["id"]) is not None                      # list.*, post.*, sidebar.*, files.*
        assert all(keybindings.normalize(t, alone) == t for t in a["keys"]), a   # canonical already
        assert set(a["on"]) <= {"mac", "ipad"}
    assert keybindings.clash({}) is None, "the defaults clash"
    values = c.get("/v1/me/config", headers=james).json()["values"]
    assert values["app.keys.panels.split_right"] == ["cmd+d", "ctrl+w>v"] and values["app.keys.thread.edit_last"] == []

    # kept canonical; one key twice is once; [] is none
    r = c.put("/v1/me/config", headers=james, json={"version": 0, "values": {
        "app.keys.panels.split_right": ["cmd+shift+e", "shift+cmd+e"], "app.keys.thread.stop_agent": []}})
    assert r.status_code == 200, r.text
    got, v = r.json()["values"], r.json()["version"]
    assert got["app.keys.panels.split_right"] == ["shift+cmd+e"] and got["app.keys.thread.stop_agent"] == []

    for bad, says in ((["shift+d"], "ctrl, opt or cmd"), (["cmd+D"], "lowercase"), (["super+d"], "modifier"),
                      ("cmd+d", "a list of keys"), (["cmd+a", "cmd+b", "cmd+c", "cmd+e", "cmd+g"], "at most 4"),
                      (["cmd++"], "+ joins")):
        r = c.put("/v1/me/config", headers=james, json={"version": v, "values": {"app.keys.thread.rename": bad}})
        assert r.status_code == 400 and says in r.json()["error"]["message"], (bad, r.text)

    # a key does one thing: ⌘K is Jump To's; a swap is one change
    r = c.put("/v1/me/config", headers=james, json={"version": v, "values": {"app.keys.thread.rename": ["cmd+k"]}})
    assert r.status_code == 400
    assert "go.jump" in r.json()["error"]["message"] and "thread.rename" in r.json()["error"]["message"]
    r = c.put("/v1/me/config", headers=james, json={"version": v, "values": {
        "app.keys.thread.rename": ["cmd+k"], "app.keys.go.jump": ["shift+cmd+k"]}})
    assert r.status_code == 200, r.text
    v = r.json()["version"]
    # the old ⌘D is free now that Split Right has another; a panel key with several panels may share one
    r = c.put("/v1/me/config", headers=james, json={"version": v, "values": {
        "app.keys.thread.copy_link": ["cmd+d"], "app.keys.panels.focus_up": ["cmd+d"]}})
    assert r.status_code == 200, r.text
    r = c.put("/v1/me/config", headers=james, json={"version": r.json()["version"], "values": {
        "app.keys.panels.focus_down": ["cmd+d"]}})
    assert r.status_code == 400 and "panels.focus_up" in r.json()["error"]["message"]


def test_keys_one_after_the_other_as_in_neovim_and_ghostty(env):  # noqa: F811
    """James, thread 5827 [6771]: Neovim first, then Ghostty. A sequence is its keys joined by ">" (Ghostty's
    syntax): ctrl+w>h moves to the panel on the left, gg goes to the top. A key that starts another clashes
    with it, as the longer could never be pressed."""
    from messageboard.server import keybindings

    c, james = env["client"], env["james"]
    values = c.get("/v1/me/config", headers=james).json()["values"]
    assert values["app.keys.panels.focus_left"] == ["opt+cmd+left", "ctrl+w>h"]
    assert values["app.keys.list.first"] == ["g>g", "home"] and values["app.keys.thread.rename"] == ["f2"]
    assert keybindings.normalize("ctrl+w>shift+h") == "ctrl+w>shift+h"
    r = c.put("/v1/me/config", headers=james, json={"version": 0, "values": {
        "app.keys.panels.split_right": ["ctrl+w>shift+v", "cmd+d"], "app.keys.thread.edit_last": ["f3"],
        "app.keys.sidebar.open": ["o", "l"]}})
    assert r.status_code == 200, r.text
    v = r.json()["version"]
    for bad, says in (({"app.keys.thread.rename": ["ctrl+w"]}, "panels.split_right"),       # starts ctrl+w>v
                      ({"app.keys.list.done": ["g"]}, "list.first"),                      # starts g>g
                      ({"app.keys.thread.rename": ["g>g"]}, "starts with ctrl, opt or cmd"),
                      ({"app.keys.thread.rename": ["ctrl+a>b>c>d"]}, "at most 3"),
                      ({"app.keys.thread.rename": ["ctrl+w>"]}, "> joins")):
        r = c.put("/v1/me/config", headers=james, json={"version": v, "values": bad})
        assert r.status_code == 400 and says in r.json()["error"]["message"], (bad, r.text)


def test_the_thread_lists_a_posts_and_a_files_keys_can_be_one_key(env):  # noqa: F811
    """James, thread 5827 [6746]: everything by the keyboard, the list's and a post's keys too. Taken only
    there, never while typing, they may be a key on its own; two places may share one, one place may not."""
    c, james = env["client"], env["james"]
    r = c.put("/v1/me/config", headers=james, json={"version": 0, "values": {
        "app.keys.list.next": ["n"], "app.keys.post.next": ["down", "n"], "app.keys.list.shortcuts": ["shift+/"]}})
    assert r.status_code == 200, r.text
    assert r.json()["values"]["app.keys.list.next"] == ["n"]
    v = r.json()["version"]
    for bad, says in (({"app.keys.view.refresh": ["n"]}, "only the keys of the thread list"),
                      ({"app.keys.list.previous": ["n"]}, "list.next"),
                      ({"app.keys.list.previous": ["cmd+k"]}, "go.jump")):
        r = c.put("/v1/me/config", headers=james, json={"version": v, "values": bad})
        assert r.status_code == 400 and says in r.json()["error"]["message"], (bad, r.text)


def test_vim_keys_in_the_reply_box_are_off_until_turned_on(env):  # noqa: F811
    """James, thread 649 [6925]: a vim mode for the reply box, set in config and off by default."""
    c, james = env["client"], env["james"]
    keys = {k["key"]: k for k in c.get("/v1/config/schema", headers=james).json()["keys"]}
    assert keys["app.compose.vim"]["type"] == "bool" and keys["app.compose.vim"]["default"] is False
    assert c.get("/v1/me/config", headers=james).json()["values"]["app.compose.vim"] is False
    r = c.put("/v1/me/config", headers=james, json={"version": 0, "values": {"app.compose.vim": True}})
    assert r.status_code == 200 and r.json()["values"]["app.compose.vim"] is True, r.text
    r = c.put("/v1/me/config", headers=james, json={"version": r.json()["version"], "values": {"app.compose.vim": "on"}})
    assert r.status_code == 400, r.text
