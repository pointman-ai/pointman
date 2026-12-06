"""ListEvents' node.updated answers the same on both cores (MB-1071): with MB_TEST_CORE=rust, each page here is the Rust
core's (event_nodes.rs) and is checked against Python's for the same request on the same database. A node with every
part a Node has: its heartbeat's extensions and forms, folder-watching, a harness's forms from the catalogue with
the items sealed to its machine, resident sessions, usage, its kept node.toml; then a node gone from the list, one
on the stream, and a heartbeat Rust leaves to Python (a number as text, which pydantic reads)."""

import json
import time

import httpx
import pytest

from messageboard.server import db, names, node_settings
from tests import both_cores
from tests.conftest import put_in_catalogue
from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_rust_attention import ms
from tests.test_terminals import stream
from tests.test_typed_events import cursor, of, since
from tests.test_video_panes import NODE, core  # noqa: F401  (core is a fixture)

pytestmark = pytest.mark.both_cores

W = "/v1/workspaces/ws_1"
VENDOR = '''[extension]
id="vendor"
name="Vendor"
version="0.1.0"
publisher="aurelio"
summary="A harness"
[harness]
binaries=["vendor"]
protocol="text"
[harness.install]
from="npm"
package="vendor"
[harness.run]
args=["{prompt}"]
[harness.key]
secret="vendor.key"
env="VENDOR_KEY"
[permissions]
secrets=["vendor.key"]
[[credentials]]
id="key"
title="Vendor key"
help="From your Vendor account."
item="vendor.key"
placeholder="vk-…"
[[commands]]
kind="vendor.add"
title="Add key"
slash="add"
form="key"
params={type="object"}
'''
INFO = {"hostname": "studio", "platform": "darwin", "version": "0.9.1", "disk_free_gb": 41.5,
        "extensions": [{"id": "rota", "version": "0.4.0", "state": "running",
                        "credentials": [{"id": "account", "title": "Claude account", "item": "rota.{label}",
                                         "needed": 2, "have": 1, "sign_in": True, "junk": 1}]},
                       {"id": "browser", "version": "0.2.0", "state": "starting",
                        "credentials": [{"id": "login", "title": "Test login", "item": "browser.{label}", "open": True,
                                         "fields": [{"name": "URL", "title": "Sign-in page", "plain": True},
                                                    {"name": "PASSWORD", "title": "Password", "optional": True}]}]},
                       {"id": "vendor", "version": "0.0.9", "state": "running"}, "not one", {"id": ""}],
        "root": "/Users/j/Pointman", "queue": {"waiting": 2, "queued": 1, "published": 30, "failed": 1,
                                                 "active": [{"path": "a.mov", "stage": "upload", "progress": 0.5,
                                                             "started": 1764990000.25}, "skip"]},
        "failures": [{"path": "b.mov", "error": "too big", "attempts": 3}, {"error": "no path"}]}


def ok(r, status=200) -> dict:
    assert r.status_code == status, r.text
    return r.json() if r.content else {}


def nodes_since(c, who, after: dict, core: str = "rust", cut=lambda e: e) -> list[dict]:
    """The page's node.updated payloads since `after`; on the Rust core, the same as Python's core gives, the page
    answered by `core`."""
    path = f"{W}/events?after={after['id']}"
    r = c.get(path, headers=who)
    got = ok(r)
    if both_cores.LIVE:
        (live,) = both_cores.LIVE.values()
        assert r.headers["x-pointman-core"] == core, path
        python = httpx.get(live.python.url + path, headers=who)
        assert python.headers["x-pointman-core"] == "python"
        assert [cut(e) for e in of(ms(got), "nodeUpdated")] == [cut(e) for e in of(ms(python.json()), "nodeUpdated")]
    return [e["nodeUpdated"] for e in of(got, "nodeUpdated")]


def heard(c, james, mac, info: dict) -> dict:
    """A heartbeat whose only event is a node.updated: its extensions said once before (each new one is an
    extension.updated, not drawn here), then its disk moved. The cursor from between the two."""
    assert c.post("/api/agent/heartbeat", json={"info": {**info, "disk_free_gb": 3}}, headers=mac).status_code == 200
    start = cursor(c, james)
    assert c.post("/api/agent/heartbeat", json={"info": info}, headers=mac).status_code == 200
    return start


def a_node(data, token: str = "mac") -> int:
    """`token` as a node's (its kind), its id."""
    conn = db.connect(data / "board.db")
    try:
        conn.execute("UPDATE tokens SET kind = 'node' WHERE name = ?", (token,))
        return conn.execute("SELECT id FROM tokens WHERE name = ?", (token,)).fetchone()[0]
    finally:
        conn.close()


def studio_parts(data) -> None:
    """The studio machine's key, health (the vendor harness installed), a vendor key sealed to it, a resident agent,
    two sessions' usage and its kept node.toml."""
    put_in_catalogue(data / "board.db", {"extension.toml": VENDOR})
    conn = db.connect(data / "board.db")
    try:
        studio = names.machine_number(conn, "studio", make=True)
        james_member = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
        now = time.time()
        conn.execute("INSERT INTO machine_keys (machine_id, public_key, token_name, updated_at, opens) "
                     "VALUES (?, 'age1studio', 'mac', 0, 'v1,v2')", (studio,))
        conn.execute("INSERT INTO node_health (workspace_id, machine_id, parts, reported_at) VALUES (1, ?, ?, ?)",
                     (studio, json.dumps([{"id": "harness/vendor", "kind": "harness", "version": "1.2.0"},
                                          {"id": "extension/rota", "kind": "extension"}]), now))
        for name in ("vendor.key", "vendor.key.work", "vendor.keys"):
            item = conn.execute("INSERT INTO vault_items (name, created_by, created_at) VALUES (?, ?, ?) RETURNING id",
                                (name, james_member, now)).fetchone()[0]
            secret = conn.execute("""INSERT INTO secrets (shared_by, recipients, status, created_at, item_id, version)
                                     VALUES (?, '[]', 'ready', ?, ?, 1) RETURNING id""",
                                  (james_member, now, item)).fetchone()[0]
            conn.execute("INSERT INTO secret_seals (secret_id, machine_id, sealed) VALUES (?, ?, 'x')", (secret, studio))
        scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
        conn.execute("""INSERT INTO resident_sessions (machine_id, member_id, state, since, state_since, updated_at)
                        VALUES (?, ?, 'working', ?, ?, ?)""", (studio, scene, now - 60, now - 30.123, now))
        conn.execute("""INSERT INTO machine_sessions (machine_id, session_id, name, seen_at, member_id, ram_mb, procs, top,
                                                      scratch_mb, scratch_partial)
                        VALUES (?, 's-1', NULL, ?, ?, 2048.5, 7, ?, 120.0, true),
                               (?, 'abcdef0123456789', NULL, ?, NULL, 512, NULL, NULL, NULL, NULL)""",
                     (studio, now - 5, scene, json.dumps([["claude", 900.25], ["node", 300]]), studio, now - 10))
        node_settings.keep(conn, 1, "studio", settings={"diskWarnGb": 20}, version="h-1",
                           awake={"holding": True, "reason": "a run"})
    finally:
        conn.close()


def test_a_node_with_every_part(env):  # noqa: F811
    c, james, mac = env["client"], env["james"], env["mac"]
    node = a_node(env["data"])
    studio_parts(env["data"])
    [said] = nodes_since(c, james, heard(c, james, mac, INFO))
    n = said["now"]
    assert said["node"] == {"id": f"node_{node}"} and n["machine"]["name"] == "studio" and n["online"]
    assert (n["via"], n["opens"], n["settingsVersion"]) == ("VIA_HTTP", ["v1", "v2"], "h-1")
    vendor = [e for e in n["extensions"] if e["id"] == "vendor"]
    assert vendor[0]["credentials"][0]["have"] == 2          # vendor.key and vendor.key.work, not vendor.keys
    assert n["sessions"][0]["state"] == "STATE_WORKING" and [u["who"] for u in n["usage"]] == ["scene", "abcdef01"]
    assert n["publishing"]["failures"] == [{"path": "b.mov", "error": "too big", "attempts": 3}]


def test_a_harness_only_the_catalogue_knows_and_a_node_gone(env):  # noqa: F811
    c, james, mac = env["client"], env["james"], env["mac"]
    node = a_node(env["data"])
    studio_parts(env["data"])
    start = heard(c, james, mac, {**INFO, "extensions": INFO["extensions"][:2]})   # its heartbeat doesn't list vendor
    [said] = nodes_since(c, james, start)
    [vendor] = [e for e in said["now"]["extensions"] if e["id"] == "vendor"]
    assert (vendor["version"], vendor["state"], vendor["credentials"][0]["have"]) == ("1.2.0", "installed", 2)
    # it's no longer a node of the workspace's: its event says which, and no `now`
    conn = db.connect(env["data"] / "board.db")
    try:
        conn.execute("UPDATE tokens SET kind = NULL WHERE id = ?", (node,))
    finally:
        conn.close()
    assert nodes_since(c, james, start) == [{"node": {"id": f"node_{node}"}}]


def test_a_node_on_the_stream(core):  # noqa: F811
    c, james, mac = core["c"], core["james"], core["mac"]
    start = cursor(c, james)
    # Python's last_seen_at moves with each frame, kept only in its memory (event_nodes.rs)
    cut = lambda e: {**e, "nodeUpdated": {**e["nodeUpdated"], "now": {  # noqa: E731
        k: v for k, v in e["nodeUpdated"].get("now", {}).items() if k != "lastSeenAt"}}}
    with stream(c, mac, NODE):
        assert c.post("/api/agent/heartbeat", json={"info": {"hostname": "studio", "version": "0.1.0"}},
                      headers=mac).status_code == 200
        got = nodes_since(c, james, start, cut=cut)
        on = [e["now"] for e in got if e["now"].get("via") == "VIA_STREAM"]
        assert on and on[-1]["kinds"] == ["pane.open"] and on[-1]["online"]


def test_a_heartbeat_rust_doesnt_read_as_python_goes_to_python(env):  # noqa: F811
    c, james, mac = env["client"], env["james"], env["mac"]
    a_node(env["data"])
    nodes_since(c, james, heard(c, james, mac, {**INFO, "disk_free_gb": "12.5"}), core="python")
    later = cursor(c, james)
    assert c.post("/api/agent/heartbeat", json={"info": INFO}, headers=mac).status_code == 200
    [said] = nodes_since(c, james, later)
    assert said["now"]["diskFreeGb"] == 41.5
