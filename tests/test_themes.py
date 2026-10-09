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
    assert c.get("/v1/me/themes", headers=james).json() == {"person": "james", "version": 0, "themes": [],
                                                           "updated_at": None, "updated_by": None}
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
    r = put("mine", MINE + "\n# " + "x" * themes.MAX_BYTES)          # ThemeIn's max_length: a 422, as core's are
    assert r.status_code == 422 and r.json()["error"]["code"] == "invalid_request"
    r = put("mine", MINE + "\n# " + "é" * (themes.MAX_BYTES // 2))     # under 64 K characters, over 64 KB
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
    make_token(env["data"], "intruder", "daemon", "agent")
    conn = db.connect(env["data"] / "board.db")
    bind(conn, "mac", "studio", "james")
    bind(conn, "box", "olivebox", "olive")
    frames: dict[str, list] = {"mac": [], "box": [], "intruder": []}

    def sender(token):
        async def send(frame):
            frames[token].append(frame)
        return send

    streams = env["app"].state.streams
    # the intruder says it's on studio too, but studio's key came with mac's token
    for i, (machine, token) in enumerate((("studio", "mac"), ("olivebox", "box"), ("studio", "intruder"))):
        streams.nodes[f"conn-{i}"] = stream.Node(conn_id=f"conn-{i}", name=f"{machine}-rs", machine=machine,
                                                 version="0.2.0", protocol=1, kinds=[], token_name=token,
                                                 send=sender(token))
    try:
        assert c.put("/v1/me/themes/mine", headers=james, json={"version": 0, "toml": MINE}).status_code == 200
        assert c.put("/v1/me/themes/mine", headers=james, json={"version": 1, "toml": MINE}).status_code == 200
        assert c.request("DELETE", "/v1/me/themes/mine", headers=james, json={"version": 1}).status_code == 200
    finally:
        streams.nodes.clear()
    assert frames == {"mac": [{"t": "themes", "version": 1}, {"t": "themes", "version": 2}], "box": [], "intruder": []}


def test_only_the_token_that_sent_a_machines_key_speaks_for_its_person(env, builtins):  # noqa: F811
    """MB-382's review (5827 [6370]): a token binds to whichever machine name it says first, so a second node
    token saying "studio" could read and delete james's themes and settings, the audit naming james."""
    c, james, mac = env["client"], env["james"], env["mac"]
    intruder = make_token(env["data"], "intruder", "daemon", "agent")
    conn = db.connect(env["data"] / "board.db")
    bind(conn, "mac", "studio", "james")
    token_id = conn.execute("SELECT id FROM tokens WHERE name = 'intruder'").fetchone()[0]
    conn.execute("INSERT INTO node_machines (token_id, machine, bound_at) VALUES (?, 'studio', ?)", (token_id, time.time()))
    assert c.put("/v1/me/themes/mine", headers=james, json={"version": 0, "toml": MINE}).status_code == 200
    for method, path, body in (("GET", "/v1/node/themes", None),
                               ("PUT", "/v1/node/themes/ours", {"version": 1, "toml": MINE.replace('"mine"', '"ours"')}),
                               ("DELETE", "/v1/node/themes/mine", {"version": 1}),
                               ("GET", "/v1/node/config", None),
                               ("PUT", "/v1/node/config", {"version": 0, "values": {"app.panes.agents": False}})):
        r = c.request(method, path, headers=intruder, json=body)
        assert r.status_code == 403 and "came with another node's token" in r.json()["error"]["message"], (path, r.text)
    assert [t["id"] for t in c.get("/v1/me/themes", headers=james).json()["themes"]] == ["mine"]
    assert c.get("/v1/me/config", headers=james).json()["version"] == 0
    assert conn.execute("SELECT count(*) FROM audit WHERE action IN ('themes.set', 'config.set')").fetchone()[0] == 1
    # the node that sent the key still does
    assert c.get("/v1/node/themes", headers=mac).json()["version"] == 1
    assert c.get("/v1/node/config", headers=mac).status_code == 200


ODD = ['["x"]', "{ a = 1 }", "[[1, 2]]", "[{ a = 1 }]", "1979-05-27T07:32:00Z", "inf", "nan", "-1", "1.5", "true",
       '""', '"x"', "[]", "{}", '"#FF2E97\\n"']


def test_odd_values_anywhere_are_problems_never_errors():
    """MB-382's review: `kind = ["x"]` or `{a=1}` raised TypeError (a 500). Every key of mine.toml, each odd value."""
    lines = MINE.splitlines()
    for i, line in enumerate(lines):
        if " = " not in line or line.startswith(("#", " ")):
            continue
        key = line.split(" = ")[0]
        for value in ODD:
            text = "\n".join([*lines[:i], f"{key} = {value}", *lines[i + 1:]]) + "\n"
            _, problems = themes.check(text)        # never raises
            assert all(isinstance(p, themes.Problem) and p.message for p in problems), (key, value)


def test_deep_nesting_and_lone_surrogates_are_400s(env, builtins):  # noqa: F811
    c, james = env["client"], env["james"]
    deep = MINE.replace("x = 0.5", "x = " + "[" * 5000 + "]" * 5000)
    r = c.put("/v1/me/themes/mine", headers=james, json={"version": 0, "toml": deep})
    assert r.status_code == 400 and "nested too deep" in r.json()["error"]["message"], r.text
    # JSON's \ud800 is a lone surrogate: no UTF-8 for it, nor Postgres. ThemeIn turns it away (a 422), and
    # the check would too
    lone = MINE.replace('name = "Mine"', 'name = "Mine \ud800"')
    r = c.put("/v1/me/themes/mine", headers={**james, "content-type": "application/json"},
              content=json.dumps({"version": 0, "toml": lone}))
    assert r.status_code == 422 and r.json()["error"]["code"] == "invalid_request", r.text
    assert "lone surrogate" in themes.check_theme("mine", lone)[0].message
    assert c.get("/v1/me/themes", headers=james).json()["version"] == 0


def test_a_persons_themes_fit_in_one_answer_to_a_node(env, builtins):  # noqa: F811
    """MB-382's review: 100 × 64 KB could pass the stream's 8 MiB answer once escaped. 50 at most, each at most
    64 KB (and ThemeIn says so), so even all quotes, escaped to twice their size, fit."""
    from messageboard.server import stream as core_stream

    c, james = env["client"], env["james"]
    conn = db.connect(env["data"] / "board.db")
    me = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    for n in range(themes.MAX_THEMES):
        theme_id = f"t{n:02d}"
        text = MINE.replace('id = "mine"', f'id = "{theme_id}"')
        text += "# " + '"' * (themes.MAX_BYTES - len(text.encode()) - 3) + "\n"
        assert len(text.encode()) <= themes.MAX_BYTES
        themes.save(conn, me, n, theme_id, text, me)
    r = c.put("/v1/me/themes/one-more", headers=james,
              json={"version": themes.MAX_THEMES, "toml": MINE.replace('"mine"', '"one-more"')})
    assert r.status_code == 400 and f"you have {themes.MAX_THEMES} themes" in r.json()["error"]["message"]
    body = c.get("/v1/me/themes", headers=james).content
    assert len(body) < core_stream.MAX_REPLY * 0.85, len(body)
    r = c.put("/v1/me/themes/t00", headers=james,
              json={"version": themes.MAX_THEMES, "toml": "#" * (themes.MAX_BYTES + 1)})
    assert r.status_code == 422 and "toml" in r.json()["error"]["message"], r.text


def test_the_schemas_bounds_and_reserved_ids_hold():
    """configurate, 5827 [6372]: every number's min/max, a cap on scene.layer (themescenes adds them) and the
    id `automatic` reserved for the apps' own look (themefiles adds it), each held wherever schema.toml says."""
    import copy

    sch = copy.deepcopy(themes.schema())
    sch["scene"]["keys"]["layer"]["max"] = 2
    sch["layer"]["sun"]["keys"]["size"].update(min=0.01, max=0.5)
    sch["theme"]["keys"]["id"]["reserved"] = ["automatic"]
    sch["theme"]["keys"]["name"]["min"] = 2
    _, problems = themes.check(MINE, sch)
    assert [(p.path, p.line) for p in problems] == [("scene.layer", 63)] and "at most 2 layers, not 3" in str(problems[0])
    one = MINE[:MINE.index("[[scene.layer]]\nkind = \"stars\"")]
    for edit, path, said in (("size = 0.16", "size = 0.9", "scene.layer[0].size"),
                             ('id = "mine"', 'id = "automatic"', "theme.id"),
                             ('name = "Mine"', 'name = "M"', "theme.name")):
        _, problems = themes.check(one.replace(edit, path, 1), sch)
        assert [p.path for p in problems] == [said], problems
    assert "the apps use that id themselves" in str(themes.check(one.replace('"mine"', '"automatic"'), sch)[1][0])
