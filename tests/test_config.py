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
    assert keys[ON_EXIT]["default"] == "retry" and keys[ON_EXIT]["doc"]
    assert keys["app.panes.agents"] == {**keys["app.panes.agents"], "type": "bool", "default": True}


def test_settings_are_set_checked_versioned_and_reach_only_their_own_apps(env):  # noqa: F811
    c, james = env["client"], env["james"]
    first = c.get("/v1/me/config", headers=james).json()
    assert first["version"] == 0 and first["values"][ON_EXIT] == "retry" and first["set"] == []
    cursor = c.get("/v1/workspaces/ws_1/events", headers=james).json()["next"]
    r = c.put("/v1/me/config", headers=james, json={"version": 0, "values": {ON_EXIT: "close"}})
    assert r.status_code == 200, r.text
    assert r.json()["version"] == 1 and r.json()["values"][ON_EXIT] == "close" and r.json()["set"] == [ON_EXIT]
    assert r.json()["updated_by"] == "james"
    # another device with the old version: 409, with what's there now
    stale = c.put("/v1/me/config", headers=james, json={"version": 0, "values": {ON_EXIT: "retry"}})
    assert stale.status_code == 409 and stale.json()["error"]["current"]["values"][ON_EXIT] == "close"
    # no such setting, or a value it doesn't take
    for bad in ({"app.panes.nope": 1}, {ON_EXIT: "explode"}, {"app.panes.agents": "yes"}, {}):
        r = c.put("/v1/me/config", headers=james, json={"version": 1, "values": bad})
        assert r.status_code == 400, (bad, r.text)
    events = c.get(f"/v1/workspaces/ws_1/events?after={cursor}", headers=james).json()["items"]
    [e] = [e for e in events if e["type"] == "config.updated"]
    assert e["config"]["values"][ON_EXIT] == "close" and e["post_id"] is None
    olive = make_token(env["data"], "olive", "member", "human")
    theirs = c.get(f"/v1/workspaces/ws_1/events?after={cursor}", headers=olive).json()["items"]
    assert not [e for e in theirs if e["type"] == "config.updated"]
    assert c.get("/v1/me/config", headers=olive).json()["values"][ON_EXIT] == "retry"      # theirs are their own
    # null: back to the default
    r = c.put("/v1/me/config", headers=james, json={"version": 1, "values": {ON_EXIT: None}})
    assert r.json()["values"][ON_EXIT] == "retry" and r.json()["set"] == [] and r.json()["version"] == 2
    conn = db.connect(env["data"] / "board.db")
    assert [row[0] for row in conn.execute("SELECT action FROM audit WHERE action = 'config.set'")] == ["config.set"] * 2


def test_the_panes_switch_is_one_setting_with_two_routes(env):  # noqa: F811
    c, james = env["client"], env["james"]
    r = c.put("/v1/me/config", headers=james, json={"version": 0, "values": {"app.panes.agents": False}})
    assert r.json()["values"]["app.panes.agents"] is False and "app.panes.agents" in r.json()["set"]
    assert c.get("/v1/me/panes", headers=james).json()["agents"] is False
    c.put("/v1/me/panes", headers=james, json={"agents": True, "blocked": ["scene"]})
    got = c.get("/v1/me/config", headers=james).json()
    assert got["values"]["app.panes.agents"] is True
    c.put("/v1/me/config", headers=james, json={"version": got["version"], "values": {"app.panes.agents": None}})
    assert c.get("/v1/me/panes", headers=james).json() == {"agents": True, "blocked": ["scene"]}   # blocked kept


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
    assert c.get("/v1/node/config", headers=mac).status_code == 404       # nobody approved its key yet
    conn.execute("UPDATE machine_keys SET approved_key = public_key, approved_by = 'james' WHERE machine = 'studio'")
    assert c.get("/v1/node/config", headers=mac).json()["values"][ON_EXIT] == "retry"
    r = c.put("/v1/node/config", headers=mac, json={"version": 0, "values": {ON_EXIT: "close"}})   # app.toml edited
    assert r.status_code == 200 and r.json()["updated_by"] == "james"
    assert c.get("/v1/me/config", headers=james).json()["values"][ON_EXIT] == "close"
