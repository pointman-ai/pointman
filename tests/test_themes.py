"""A person's own theme files (MB-382; James, thread 5827 [6198]; docs/dev/themes.md § Sync): checked against
themes/schema.toml, kept in core the same on every device of theirs, told to their apps (`themes.updated`) and
to the nodes of the machines they approved (a `themes` frame), which keep ~/.config/pointman/themes/ in step."""

import json
import shutil
import time
from pathlib import Path

import pytest

from messageboard.server import db, stream, themes

from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_server import make_token

REPO = Path(__file__).resolve().parents[1]
FIXTURES = REPO / "tests/fixtures/themes"
MINE = (FIXTURES / "mine.toml").read_text()
CASES = json.loads((FIXTURES / "checks.json").read_text())["cases"]


@pytest.mark.parametrize("case", CASES, ids=[c["name"] for c in CASES])
def test_core_checks_a_file_as_the_cli_does(case):
    """The cases node/src/themes.rs checks too: the same problems, by key and line, from both."""
    assert case["from"] in MINE
    text = MINE.replace(case["from"], case["to"], 1) if case["from"] else MINE
    _, problems = themes.check(text)
    assert sorted((p.path, p.line) for p in problems) == sorted((p["path"], p["line"]) for p in case["problems"]), \
        [str(p) for p in problems]
    assert all(p.message for p in problems)


@pytest.mark.parametrize("path", sorted(p for p in (REPO / "themes").glob("*.toml") if p.name != "schema.toml"),
                         ids=lambda p: p.stem)
def test_every_built_in_theme_is_one(path):
    doc, problems = themes.check(path.read_text())
    assert not problems, [str(p) for p in problems]
    assert doc["theme"]["id"] == path.stem


@pytest.fixture
def builtins(tmp_path, monkeypatch):
    """themes/ with one built-in, dusk, whatever the repo's has."""
    folder = tmp_path / "themes"
    folder.mkdir()
    shutil.copy(REPO / "themes/schema.toml", folder)
    (folder / "dusk.toml").write_text(MINE.replace('id = "mine"', 'id = "dusk"'))
    monkeypatch.setattr(themes, "folder", lambda: folder)
    return folder


def test_themes_are_put_checked_versioned_and_reach_only_their_own_apps(env, builtins):  # noqa: F811
    c, james = env["client"], env["james"]
    assert c.get("/v1/me/themes", headers=james).json() == {"version": 0, "themes": [], "updated_at": None,
                                                           "updated_by": None}
    cursor = c.get("/v1/workspaces/ws_1/events", headers=james).json()["next"]
    r = c.put("/v1/me/themes/mine", headers=james, json={"version": 0, "toml": MINE})
    assert r.status_code == 200, r.text
    got = r.json()
    assert got["version"] == 1 and got["updated_by"] == "james"
    assert [(t["id"], t["toml"]) for t in got["themes"]] == [("mine", MINE)] and got["themes"][0]["updated_at"]
    # another device with the old version: 409, with what's there now
    stale = c.put("/v1/me/themes/mine", headers=james, json={"version": 0, "toml": MINE.replace("Mine", "Ours")})
    assert stale.status_code == 409 and stale.json()["error"]["code"] == "conflict"
    assert stale.json()["error"]["current"]["version"] == 1
    assert stale.json()["error"]["current"]["themes"][0]["toml"] == MINE
    # the same file again changes nothing: no new version, event or audit row
    same = c.put("/v1/me/themes/mine", headers=james, json={"version": 1, "toml": MINE})
    assert same.status_code == 200 and same.json()["version"] == 1

    events = c.get(f"/v1/workspaces/ws_1/events?after={cursor}", headers=james).json()["items"]
    [e] = [e for e in events if e["type"] == "themes.updated"]
    assert e["themes"] == {"version": 1} and e["post_id"] is None
    olive = make_token(env["data"], "olive", "member", "human")
    theirs = c.get(f"/v1/workspaces/ws_1/events?after={cursor}", headers=olive).json()["items"]
    assert not [e for e in theirs if e["type"] == "themes.updated"]
    assert c.get("/v1/me/themes", headers=olive).json()["themes"] == []         # theirs are their own

    # a second one, then the first deleted
    r = c.put("/v1/me/themes/ours", headers=james,
              json={"version": 1, "toml": MINE.replace('id = "mine"', 'id = "ours"')})
    assert r.status_code == 200 and [t["id"] for t in r.json()["themes"]] == ["mine", "ours"]
    r = c.request("DELETE", "/v1/me/themes/mine", headers=james, json={"version": 2})
    assert r.status_code == 200, r.text
    assert r.json()["version"] == 3 and [t["id"] for t in r.json()["themes"]] == ["ours"]
    assert c.request("DELETE", "/v1/me/themes/mine", headers=james, json={"version": 2}).status_code == 409
    gone = c.request("DELETE", "/v1/me/themes/mine", headers=james, json={"version": 3})
    assert gone.status_code == 404 and gone.json()["error"]["code"] == "not_found"

    conn = db.connect(env["data"] / "board.db")
    rows = conn.execute("SELECT action, target, detail FROM audit WHERE action = 'themes.set' ORDER BY id").fetchall()
    assert [json.loads(r["detail"]) for r in rows] == [{"theme": "mine", "deleted": False},
                                                       {"theme": "ours", "deleted": False},
                                                       {"theme": "mine", "deleted": True}]
    me = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    assert {r["target"] for r in rows} == {f"member:{me}"}


def test_a_file_that_isnt_a_theme_is_a_400_naming_the_problem(env, builtins):  # noqa: F811
    c, james = env["client"], env["james"]

    def put(theme_id, text):
        return c.put(f"/v1/me/themes/{theme_id}", headers=james, json={"version": 0, "toml": text})

    r = put("mine", MINE.replace('accent = "#FF2E97"', 'accent = "#FF2E9"'))
    assert r.status_code == 400 and r.json()["error"]["code"] == "invalid_request"
    err = r.json()["error"]
    assert err["message"].startswith("mine.toml: line 19: hues.accent: is a colour"), err["message"]
    assert err["problems"] == [{"path": "hues.accent", "line": 19, "message": err["problems"][0]["message"]}]
    r = put("mine", MINE.replace('scheme = "dark"\norder = 120', 'scheme = "dim"\norder = "first"'))
    assert "(and 1 more)" in r.json()["error"]["message"] and len(r.json()["error"]["problems"]) == 2
    r = put("mine", MINE.replace('accent = "#FF2E97"', "accent = "))
    assert r.status_code == 400 and "line 19: isn't TOML" in r.json()["error"]["message"]
    # the file's id is its name
    r = put("yours", MINE)
    assert r.status_code == 400 and "is 'mine', but this is 'yours'" in r.json()["error"]["message"]
    assert r.json()["error"]["problems"][0]["line"] == 5
    # a built-in's id is a built-in's
    r = put("dusk", MINE.replace('id = "mine"', 'id = "dusk"'))
    assert r.status_code == 400 and "dusk is a built-in theme's" in r.json()["error"]["message"]
    assert "pointman themes new my-dusk --from dusk" in r.json()["error"]["message"]
    # an id that isn't one, and a file too big
    assert put("Mine", MINE.replace('"mine"', '"Mine"')).status_code == 400
    r = put("mine", MINE + "\n# " + "x" * themes.MAX_BYTES)
    assert r.status_code == 400 and "at most 64 KB" in r.json()["error"]["message"]
    assert c.get("/v1/me/themes", headers=james).json()["version"] == 0


def bind(conn, token_name: str, machine: str, approved_by: str | None):
    token_id = conn.execute("SELECT id FROM tokens WHERE name = ?", (token_name,)).fetchone()[0]
    conn.execute("INSERT INTO node_machines (token_id, machine, bound_at) VALUES (?, ?, ?)",
                 (token_id, machine, time.time()))
    conn.execute("""INSERT INTO machine_keys (machine, public_key, token_name, updated_at, approved_key, approved_by)
                    VALUES (?, 'k', ?, ?, 'k', ?)""", (machine, token_name, time.time(), approved_by))


def test_a_node_keeps_the_themes_of_who_approved_its_machine(env, builtins):  # noqa: F811
    c, james, mac = env["client"], env["james"], env["mac"]
    assert c.get("/v1/node/themes", headers=mac).status_code == 404       # not bound to a machine yet
    assert c.get("/v1/node/themes", headers=james).status_code == 403     # a person's token isn't a node's
    conn = db.connect(env["data"] / "board.db")
    bind(conn, "mac", "studio", "james")
    assert c.get("/v1/node/themes", headers=mac).json()["version"] == 0
    r = c.put("/v1/node/themes/mine", headers=mac, json={"version": 0, "toml": MINE})     # saved in the folder
    assert r.status_code == 200 and r.json()["updated_by"] == "james"
    assert [t["id"] for t in c.get("/v1/me/themes", headers=james).json()["themes"]] == ["mine"]
    r = c.put("/v1/node/themes/mine", headers=mac, json={"version": 0, "toml": MINE})
    assert r.status_code == 409 and r.json()["error"]["current"]["version"] == 1
    r = c.put("/v1/node/themes/dusk", headers=mac, json={"version": 1, "toml": MINE.replace('"mine"', '"dusk"')})
    assert r.status_code == 400 and r.json()["error"]["problems"][0]["path"] == "theme.id"
    r = c.request("DELETE", "/v1/node/themes/mine", headers=mac, json={"version": 1})    # taken out of it
    assert r.status_code == 200 and r.json()["themes"] == []
    assert c.get("/v1/me/themes", headers=james).json()["version"] == 2
    assert not any(p.startswith("/node") for p in c.get("/v1/openapi.json").json()["paths"])
    spec = c.get("/v1/openapi.json").json()["paths"]
    assert {"get"} <= set(spec["/me/themes"]) and {"put", "delete"} <= set(spec["/me/themes/{theme_id}"])


def test_a_change_is_a_frame_to_the_nodes_of_their_machines_only(env, builtins):  # noqa: F811
    c, james = env["client"], env["james"]
    make_token(env["data"], "olive", "member", "human")
    make_token(env["data"], "box", "daemon", "agent")
    conn = db.connect(env["data"] / "board.db")
    bind(conn, "mac", "studio", "james")
    bind(conn, "box", "olivebox", "olive")
    frames: dict[str, list] = {"studio": [], "olivebox": []}

    def sender(machine):
        async def send(frame):
            frames[machine].append(frame)
        return send

    streams = env["app"].state.streams
    for i, (machine, token) in enumerate((("studio", "mac"), ("olivebox", "box"))):
        streams.nodes[f"conn-{i}"] = stream.Node(conn_id=f"conn-{i}", name=f"{machine}-rs", machine=machine,
                                                 version="0.2.0", protocol=1, kinds=[], token_name=token,
                                                 send=sender(machine))
    try:
        assert c.put("/v1/me/themes/mine", headers=james, json={"version": 0, "toml": MINE}).status_code == 200
        assert c.put("/v1/me/themes/mine", headers=james, json={"version": 1, "toml": MINE}).status_code == 200
        assert c.request("DELETE", "/v1/me/themes/mine", headers=james, json={"version": 1}).status_code == 200
    finally:
        streams.nodes.clear()
    assert frames == {"studio": [{"t": "themes", "version": 1}, {"t": "themes", "version": 2}], "olivebox": []}
