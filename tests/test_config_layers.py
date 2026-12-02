"""Settings per device and per group (James, thread 7945 [8125], [8128], [8129]; docs/dev/config.md, "Per device
and per group"): each value kept with its `on`, a device reading app.toml, its kind's group, the groups that hold
it in their order, then its own file, a later one winning key by key."""

import pytest

from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_panes_per_device import app_token
from tests.test_terminals import device_key

pytestmark = pytest.mark.both_cores     # the Rust core's first calls (tests/both_cores.py)

SECTIONS = "app.today.sections"


def devices(env):
    """James's iPhone (`iphone`, mobile) and Mac mini (`mac-mini`, desktop), each an app paired as a device."""
    c = env["client"]
    out = {}
    for name, kind, label in (("James's iPhone", "KIND_MOBILE", "phone"), ("James's Mac mini", "KIND_DESKTOP", "mac")):
        headers = app_token(env["data"], "james", label)
        r = c.post("/v1/me/devices", headers=headers, json={"device": {"label": name, "key": device_key()[1],
                                                                       "kind": kind}})
        assert r.status_code == 201, r.text
        out[label] = headers
    return out


def config(c, headers, **params) -> dict:
    r = c.get("/v1/me/config", headers=headers, params=params)
    assert r.status_code == 200, r.text
    return r.json()["config"]


def put(c, headers, values, on=None, version=None):
    if version is None:
        version = config(c, headers).get("version", 0)
    body = {"version": version, "values": values, **({"on": on} if on is not None else {})}
    return c.patch("/v1/me/config", headers=headers, json=body)


def test_a_device_reads_app_toml_then_its_kind_then_its_own(env):  # noqa: F811
    c, james = env["client"], env["james"]
    d = devices(env)
    assert put(c, james, {SECTIONS: ["needs_you", "todos", "runs"], "app.vignette": 0.1}).status_code == 200
    assert put(c, james, {SECTIONS: ["needs_you"]}, on="mobile").status_code == 200
    r = put(c, d["phone"], {"app.vignette": 0.5}, on="iphone")
    assert r.status_code == 200, r.text
    got = r.json()["config"]
    assert got["device"]["name"] == "iphone" and got["values"]["app.vignette"] == 0.5     # the answer is its view

    phone = config(c, d["phone"])
    assert phone["device"]["name"] == "iphone"
    assert phone["values"] == {SECTIONS: ["needs_you"], "app.vignette": 0.5}
    assert phone["sources"] == {SECTIONS: "app.mobile.toml", "app.vignette": "app.iphone.toml"}
    mac = config(c, d["mac"])
    assert mac["device"]["name"] == "mac-mini" and mac["values"][SECTIONS] == ["needs_you", "todos", "runs"]
    assert mac["sources"] == {SECTIONS: "app.toml", "app.vignette": "app.toml"}
    cli = config(c, james)                                                  # no device: app.toml's view
    assert "device" not in cli and cli["values"]["app.vignette"] == 0.1

    # another device's or a group's view, for the CLI's --on
    assert config(c, james, on="iphone")["values"] == phone["values"]
    mobile = config(c, james, on="mobile")
    assert mobile["values"] == {SECTIONS: ["needs_you"], "app.vignette": 0.1}
    assert c.get("/v1/me/config", params={"on": "nowhere"}, headers=james).status_code == 400

    # every layer as kept, and the devices, for the node's files
    layers = config(c, james, layers="true")
    assert layers["layers"] == [{"values": {SECTIONS: ["needs_you", "todos", "runs"], "app.vignette": 0.1}},
                                {"on": "mobile", "values": {SECTIONS: ["needs_you"]}},
                                {"on": "iphone", "values": {"app.vignette": 0.5}}]
    assert layers["devices"] == [{"name": "iphone", "kind": "KIND_MOBILE"}, {"name": "mac-mini", "kind": "KIND_DESKTOP"}]

    # null takes a key off its layer; an empty layer is gone
    assert put(c, james, {"app.vignette": None}, on="iphone").status_code == 200
    after = config(c, james, layers="true")
    assert [layer.get("on") for layer in after["layers"]] == [None, "mobile"]
    assert config(c, d["phone"])["sources"]["app.vignette"] == "app.toml"


@pytest.mark.both_cores
def test_your_groups_in_their_order(env):  # noqa: F811
    c, james = env["client"], env["james"]
    d = devices(env)
    groups = [{"name": "work", "devices": ["mac-mini", "nixos"]}, {"name": "studio", "devices": ["mac-mini", "iphone"]}]
    r = put(c, james, {"groups": groups})
    assert r.status_code == 200, r.text
    ids = {x["name"]: x["id"] for x in c.get("/v1/me/devices", headers=james).json()["devices"]}
    # each device by its DeviceRef, both halves; a name none of your devices has (nixos, a machine) by its name alone
    assert r.json()["config"]["groups"] == [{"name": g["name"], "devices": [
        {"id": ids[n], "name": n} if n in ids else {"name": n} for n in g["devices"]]} for g in groups]
    assert put(c, james, {"app.vignette": 0.2}, on="work").status_code == 200
    assert put(c, james, {"app.vignette": 0.3}, on="studio").status_code == 200
    mac = config(c, d["mac"])
    assert mac["values"]["app.vignette"] == 0.3 and mac["sources"]["app.vignette"] == "app.studio.toml"   # studio is later
    assert put(c, james, {"groups": list(reversed(groups))}).status_code == 200
    assert config(c, d["mac"])["sources"]["app.vignette"] == "app.work.toml"
    phone = config(c, d["phone"])                                            # in studio, not work
    assert phone["values"]["app.vignette"] == 0.3

    for bad, says in (({"groups": [{"name": "mobile", "devices": []}]}, "built-in"),
                      ({"groups": [{"name": "iphone", "devices": []}]}, "a device or another group"),
                      ({"groups": [{"name": "Work!", "devices": []}]}, "isn't a group's name"),
                      ({"groups": [{"name": "a", "devices": []}, {"name": "a", "devices": []}]}, "another group"),
                      ({"groups": {"work": ["ipad"]}}, "a list"),
                      ({"groups": [{"name": "w", "devices": ["Not A Name"]}]}, "device names")):
        r = put(c, james, bad)
        assert r.status_code == 400 and says in r.json()["error"]["message"], (bad, r.text)
    r = put(c, james, {"groups": []}, on="mobile")
    assert r.status_code == 400 and "app.toml only" in r.json()["error"]["message"]
    r = put(c, james, {"app.vignette": 1}, on="gym")
    assert r.status_code == 400 and "no group or device called 'gym'" in r.json()["error"]["message"]

    # a group taken out of [groups] takes its layer with it (layernode, [8176]): nothing reads it any more
    assert put(c, james, {"groups": [g for g in groups if g["name"] == "studio"]}).status_code == 200
    kept = config(c, james, layers="true")["layers"]
    assert [layer.get("on") for layer in kept] == [None, "studio"]


def test_each_app_hears_its_own_view(env):  # noqa: F811
    c, james = env["client"], env["james"]
    d = devices(env)
    cursors = {k: c.get("/v1/workspaces/ws_1/events", headers=h).json()["next"]["id"] for k, h in d.items()}
    assert put(c, james, {SECTIONS: ["needs_you"]}, on="mobile").status_code == 200
    seen = {}
    for k, h in d.items():
        events = c.get("/v1/workspaces/ws_1/events", params={"after": cursors[k]}, headers=h).json()["events"]
        [e] = [e for e in events if "configUpdated" in e]
        seen[k] = e["configUpdated"]["config"]
    assert seen["phone"]["values"] == {SECTIONS: ["needs_you"]}
    assert seen["phone"]["sources"][SECTIONS] == "app.mobile.toml" and seen["phone"]["device"]["name"] == "iphone"
    assert "values" not in seen["mac"] and seen["mac"]["device"]["name"] == "mac-mini"


@pytest.mark.both_cores
def test_a_device_says_its_kind(env):  # noqa: F811
    c = env["client"]
    phone = app_token(env["data"], "james", "phone")
    key = device_key()[1]

    def create(**kind):
        return c.post("/v1/me/devices", headers=phone, json={"device": {"label": "Studio", "key": key, **kind}})

    r = create()
    assert r.status_code == 400 and "kind" in r.json()["error"]["message"], r.text
    r = create(kind="KIND_MOBILE")
    assert r.status_code == 201 and not r.json().get("existed"), r.text
    r = create()
    assert r.status_code == 201 and r.json()["existed"], r.text                           # again: kept
    james = env["james"]
    assert config(c, james, layers="true")["devices"] == [{"name": "studio", "kind": "KIND_MOBILE"}]
    assert create(kind="KIND_DESKTOP").json()["existed"]
    assert config(c, james, layers="true")["devices"] == [{"name": "studio", "kind": "KIND_DESKTOP"}]
    assert create(kind="KIND_WATCH").status_code == 400
