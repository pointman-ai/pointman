"""Your settings' calls from config_service.proto (TYPES-5, docs/dev/types.md): through /next, over today's /v1
routes, outside any workspace (me/…) and a person's alone. A setting's value is JSON as it comes (the clients define
each setting); a conflict's `current` is in the type's own JSON."""

import pytest

from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_server import make_token

pytestmark = pytest.mark.both_cores     # the Rust core's first calls (tests/both_cores.py)

ON_EXIT = "app.panes.terminal.on_exit"


def test_settings_through_the_typed_routes(env):  # noqa: F811
    c, james = env["client"], env["james"]
    first = c.get("/v1/me/config", headers=james)
    assert first.status_code == 200, first.text
    assert first.json()["config"] == {}                       # version 0, no values: the clients know the defaults
    r = c.patch("/v1/me/config", headers=james, json={"version": 0, "values": {
        ON_EXIT: "retry", "app.compose.vim": True, "app.vignette": 0.7, "app.font.size": 14,
        "app.keys.new.thread": ["cmd+e"], "app.sidebar.groups": [{"name": "work", "open": True}]}})
    assert r.status_code == 200, r.text
    config = r.json()["config"]
    assert config["version"] == 1 and config["values"] == {
        ON_EXIT: "retry", "app.compose.vim": True, "app.vignette": 0.7, "app.font.size": 14,
        "app.keys.new.thread": ["cmd+e"], "app.sidebar.groups": [{"name": "work", "open": True}]}
    assert set(config["sources"].values()) == {"app.toml"} and config["updatedAt"].endswith("Z")
    me = r.json()["linked"]["members"][0]
    assert me["handle"] == "james" and config["updatedBy"] == {"id": me["id"], "name": "james"}
    # read back: a whole number stays whole
    assert c.get("/v1/me/config", headers=james).json()["config"]["values"]["app.font.size"] == 14

    # a layer, and every layer with your devices
    r = c.patch("/v1/me/config", headers=james, json={"version": 1, "on": "mobile", "values": {ON_EXIT: "close"}})
    assert r.status_code == 200, r.text
    mobile = c.get("/v1/me/config", headers=james, params={"on": "mobile"}).json()["config"]
    assert mobile["values"][ON_EXIT] == "close" and mobile["sources"][ON_EXIT] == "app.mobile.toml"
    layers = c.get("/v1/me/config", headers=james, params={"layers": "true"}).json()["config"]["layers"]
    assert {layer.get("on") for layer in layers} == {None, "mobile"}

    # another device with the old version: refused, with what's there now as the type says it
    stale = c.patch("/v1/me/config", headers=james, json={"version": 0, "values": {ON_EXIT: "close"}})
    assert stale.status_code == 409 and stale.json()["error"]["current"]["values"][ON_EXIT] == "retry"
    assert stale.json()["error"]["current"]["version"] == 2
    # null: back to the default
    r = c.patch("/v1/me/config", headers=james, json={"version": 2, "values": {ON_EXIT: None}})
    assert ON_EXIT not in r.json()["config"]["values"]
    olive = make_token(env["data"], "olive", "member", "human")
    assert c.get("/v1/me/config", headers=olive).json()["config"] == {}    # theirs are their own


def test_what_the_typed_settings_routes_refuse(env):  # noqa: F811
    c, james = env["client"], env["james"]
    for who in (env["scene"], env["mac"]):                                     # a person's, not an agent's or a node's
        assert c.get("/v1/me/config", headers=who).status_code == 403
        assert c.patch("/v1/me/config", headers=who, json={"version": 0, "values": {ON_EXIT: "x"}}).status_code == 403
    r = c.patch("/v1/me/config", headers=james, json={"version": 0, "values": {}})
    assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == "values"
    assert c.patch("/v1/me/config", headers=james, json={"version": -1, "values": {ON_EXIT: "x"}}).status_code == 422
    for bad in ({"panes.bar": "always"}, {"app.x": {"a": 1}}, {"app.x": "s" * 2001}):    # /v1's own checks
        r = c.patch("/v1/me/config", headers=james, json={"version": 0, "values": bad})
        assert r.status_code == 400, (bad, r.text)
    assert c.get("/v1/me/config", headers=james, params={"on": "nowhere"}).status_code == 400


def test_many_reads_at_once_on_one_connection(env, monkeypatch):  # noqa: F811
    """Reads arriving together each finish, even when the core has a single database connection: a call never holds
    one connection while it waits for another (the Rust core's pool, MB_DATABASE_POOL)."""
    from concurrent.futures import ThreadPoolExecutor

    monkeypatch.setenv("MB_DATABASE_POOL", "1")
    c, james = env["client"], env["james"]
    assert c.get("/v1/me/config", headers=james).status_code == 200
    with ThreadPoolExecutor(12) as pool:
        codes = list(pool.map(lambda _: c.get("/v1/me/config", headers=james).status_code, range(12)))
    assert codes == [200] * 12
