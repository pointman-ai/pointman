"""A person's settings (MB-364/365; James, thread 4841 [5626]): dotted keys checked against a schema, the same
on every device of theirs, told to their apps (`config.updated`) and kept by the nodes of the machines they
approved (~/.config/pointman/app.toml)."""

import time

from messageboard.server import db

from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_server import make_token

ON_EXIT = "app.panes.terminal.on_exit"


def test_core_keeps_no_list_of_settings(env):  # noqa: F811
    """James, thread 649 [7053]: core stores app.* values as they come, so a new setting needs no core deploy;
    the list (settings/app.toml, keys/keys.toml) ships with the clients, and the schema route is gone."""
    c, james = env["client"], env["james"]
    assert c.get("/v1/config/schema", headers=james).status_code == 404
    r = c.put("/v1/me/config", headers=james, json={"version": 0, "values": {
        "app.compose.vim": True, "app.some_new.thing": [ "a", "b"], "app.vignette": 0.7, "app.keys.new.thread": ["cmd+e"]}})
    assert r.status_code == 200, r.text
    assert r.json()["values"] == {"app.compose.vim": True, "app.some_new.thing": ["a", "b"], "app.vignette": 0.7,
                                  "app.keys.new.thread": ["cmd+e"]}
    # core doesn't check what a setting takes, nor a clash: the clients do, before they send
    r = c.put("/v1/me/config", headers=james, json={"version": 1, "values": {
        "app.vignette": 7, "app.keys.go.jump": ["cmd+e"], "app.panes.terminal.theme": "nowhere"}})
    assert r.status_code == 200, r.text


def test_settings_are_set_shaped_versioned_and_reach_only_their_own_apps(env):  # noqa: F811
    c, james = env["client"], env["james"]
    first = c.get("/v1/me/config", headers=james).json()
    assert first["version"] == 0 and first["values"] == {} and first["set"] == []     # the clients know the defaults
    cursor = c.get("/v1/workspaces/ws_1/events", headers=james).json()["next"]
    r = c.put("/v1/me/config", headers=james, json={"version": 0, "values": {ON_EXIT: "retry"}})
    assert r.status_code == 200, r.text
    assert r.json()["version"] == 1 and r.json()["values"] == {ON_EXIT: "retry"} and r.json()["set"] == [ON_EXIT]
    assert r.json()["updated_by"] == "james"
    # another device with the old version: 409, with what's there now
    stale = c.put("/v1/me/config", headers=james, json={"version": 0, "values": {ON_EXIT: "close"}})
    assert stale.status_code == 409 and stale.json()["error"]["current"]["values"][ON_EXIT] == "retry"
    # not an app setting's name, or a value of no kind core keeps
    for bad in ({"panes.bar": "always"}, {"app.Panes": 1}, {"app": 1}, {"app.a.b.c.d.e.f.g": 1}, {"app.x-y": 1},
                {"app.x": {"a": 1}}, {"app.x": [1]}, {"app.x": "s" * 2001}, {"app.x": ["s"] * 65}, {}):
        r = c.put("/v1/me/config", headers=james, json={"version": 1, "values": bad})
        assert r.status_code == 400, (bad, r.text)
    events = c.get(f"/v1/workspaces/ws_1/events?after={cursor}", headers=james).json()["items"]
    [e] = [e for e in events if e["type"] == "config.updated"]
    assert e["config"]["values"][ON_EXIT] == "retry" and e["post_id"] is None
    olive = make_token(env["data"], "olive", "member", "human")
    theirs = c.get(f"/v1/workspaces/ws_1/events?after={cursor}", headers=olive).json()["items"]
    assert not [e for e in theirs if e["type"] == "config.updated"]
    assert c.get("/v1/me/config", headers=olive).json()["values"] == {}               # theirs are their own
    # null: back to the default
    r = c.put("/v1/me/config", headers=james, json={"version": 1, "values": {ON_EXIT: None}})
    assert ON_EXIT not in r.json()["values"] and r.json()["set"] == [] and r.json()["version"] == 2
    conn = db.connect(env["data"] / "board.db")
    assert [row[0] for row in conn.execute("SELECT action FROM audit WHERE action = 'config.set'")] == ["config.set"] * 2


def test_core_keeps_a_persons_settings_to_a_size(env):  # noqa: F811
    from messageboard.server import person_config

    c, james = env["client"], env["james"]
    many = {f"app.x.k{i}": "v" * 100 for i in range(700)}                # about 77 KiB
    r = c.put("/v1/me/config", headers=james, json={"version": 0, "values": many})
    assert r.status_code == 400 and "more than core keeps" in r.json()["error"]["message"]
    assert person_config.MOST_BYTES == 64 << 10 and c.get("/v1/me/config", headers=james).json()["version"] == 0


def test_a_list_of_tables_is_kept_as_sent(env):  # noqa: F811
    """James, thread 649 [11146]: app.sidebar.groups, the sidebar's groups of channels, is a list of tables; core
    keeps one as it comes, to a size, as it keeps everything else (the clients check what the groups say), its keys
    shaped like a setting name's parts so app.toml writes them bare (shipwright, [11364])."""
    c, james = env["client"], env["james"]
    groups = [{"name": "Work", "channels": [3, 5], "folded": True}, {"name": "Later", "channels": [], "x": 0.5},
              {"name": "s" * 200, "channels": [9], "tags": ["a", True, 1], "k" + "_2" * 15 + "x": 1}]  # 32 characters
    r = c.put("/v1/me/config", headers=james, json={"version": 0, "values": {"app.sidebar.groups": groups}})
    assert r.status_code == 200, r.text
    assert r.json()["values"]["app.sidebar.groups"] == groups
    assert c.get("/v1/me/config", headers=james).json()["values"]["app.sidebar.groups"] == groups
    one = {"name": "Work", "channels": [3]}
    for bad in ([one] * 65,                                                  # over 64 tables
                [{"name": "Work", "inner": {"a": 1}}],                       # a table in a table
                [{"name": "Work", "channels": [[3]]}],                       # a list in a list
                [{"name": "s" * 201}],                                       # a string over 200
                [{f"k{i}": 1 for i in range(17)}],                           # over 16 keys
                [{"k" * 33: 1}],                                             # a key over 32 characters
                *([{k: 1}] for k in ("", "a b", 'a"b', "Name", "1st", "a-b", "é")),  # not shaped like a key's part
                [{"name": "Work", "channels": list(range(65))}],             # a list over 64
                [one, "Work"]):                                              # tables and strings mixed
        r = c.put("/v1/me/config", headers=james, json={"version": 1, "values": {"app.sidebar.groups": bad}})
        assert r.status_code == 400 and "tables" in r.json()["error"]["message"], (bad, r.text)
    assert c.get("/v1/me/config", headers=james).json()["version"] == 1


def test_agents_may_arrange_your_panes_unless_you_say_not(env):  # noqa: F811
    """James, 4841 [5634]: a full switch, no old routes: /v1/me/panes is gone. Core reads app.panes.agents and
    app.panes.blocked as settings/app.toml says, from values kept as they came."""
    from messageboard.server import pane_agents

    c, james = env["client"], env["james"]
    assert c.get("/v1/me/panes", headers=james).status_code == 404
    conn = db.connect(env["data"] / "board.db")
    me = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    assert pane_agents.allowed(conn, me, "scene")                                       # unset: yes
    r = c.put("/v1/me/config", headers=james, json={"version": 0, "values": {"app.panes.blocked": ["@Scene", " "]}})
    assert r.status_code == 200, r.text
    assert not pane_agents.allowed(conn, me, "scene") and pane_agents.allowed(conn, me, "loupe")
    c.put("/v1/me/config", headers=james, json={"version": 1, "values": {"app.panes.agents": False}})
    assert not pane_agents.allowed(conn, me, "loupe")
    c.put("/v1/me/config", headers=james, json={"version": 2, "values": {"app.panes.agents": "no", "app.panes.blocked": "x"}})
    assert pane_agents.allowed(conn, me, "loupe"), "a value of the wrong kind reads as the default"


def test_agents_open_web_pages_in_a_pane_unless_links_open_in_your_browser(env):  # noqa: F811
    """app.links.open (James, thread 5404 [7152]), read as settings/app.toml says: unset is `pane`."""
    from messageboard.server import pane_agents

    c, james = env["client"], env["james"]
    conn = db.connect(env["data"] / "board.db")
    me = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    assert pane_agents.pages_in_panes(conn, me)
    c.put("/v1/me/config", headers=james, json={"version": 0, "values": {"app.links.open": "browser"}})
    assert not pane_agents.pages_in_panes(conn, me)
    c.put("/v1/me/config", headers=james, json={"version": 1, "values": {"app.links.open": True}})
    assert pane_agents.pages_in_panes(conn, me), "a value of the wrong kind reads as the default"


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
    assert ON_EXIT not in c.get("/v1/node/config", headers=mac).json()["values"]     # at its default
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


def test_the_list_of_app_settings_is_sound():
    """settings/app.toml, which the apps, the CLI and the Settings page read (James, thread 649 [7053]): each
    setting's name is one core keeps, its type one the clients know, and its default one it takes."""
    import tomllib

    from messageboard.server import person_config

    listed = tomllib.loads(open("settings/app.toml").read())["setting"]
    names = [s["key"] for s in listed]
    assert len(names) == len(set(names)) and "app.vignette" in names
    for s in listed:
        assert person_config.KEY.fullmatch(s["key"]) and not s["key"].startswith("app.keys."), s
        assert s["type"] in {"enum", "enums", "bool", "number", "handles", "theme", "sections", "channel_groups"} \
            and s["doc"], s
        d = s["default"]
        if s["type"] == "enum":
            assert d in s["values"], s
        elif s["type"] == "enums":
            assert s["values"] and set(d) <= set(s["values"]) and len(d) == len(set(d)), s
        elif s["type"] == "channel_groups":
            assert d == [], s
        elif s["type"] == "bool":
            assert isinstance(d, bool), s
        elif s["type"] == "number":
            assert s["min"] <= d <= s["max"], s
        elif s["type"] == "handles":
            assert d == [], s
        elif s["type"] == "sections":
            assert d == ["rings", "needs_you", "todos", "done"], s
        else:
            assert d == "auto", s
        person_config.check(s["key"], d)                                     # core keeps every default as it is
    actions = tomllib.loads(open("keys/keys.toml").read())["action"]
    assert len(actions) == len({a["id"] for a in actions})
    for a in actions:
        person_config.check(f"app.keys.{a['id']}", a["keys"])
