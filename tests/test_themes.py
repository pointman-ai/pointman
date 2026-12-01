"""A person's own theme files (MB-382; James, thread 5827 [6198]; docs/dev/themes.md § Sync): checked against
themes/schema.toml, kept in core the same on every device of theirs, told to their apps (`themes.updated`) and
to the nodes of the machines they approved (a `themes` frame), which keep ~/.config/pointman/themes/ in step."""

import json
import shutil
import time
from pathlib import Path

import pytest

from messageboard.server import db, names, stream, themes

from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_server import make_token

pytestmark = pytest.mark.both_cores     # the Rust core's first calls (tests/both_cores.py)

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


def test_chrome_is_a_hue_a_theme_may_leave_out():
    """MB-803: `chrome` colours the toolbar, the selected tab and switches. Night and Day set it to their highlight; a
    theme that leaves it out still passes, and keeps its accent there."""
    doc, problems = themes.check(MINE)                 # mine.toml's hues name no chrome
    assert not problems, [str(p) for p in problems]
    assert "chrome" not in doc["hues"]
    for name in ("night", "day"):
        doc, problems = themes.check((REPO / f"themes/{name}.toml").read_text())
        assert not problems and doc["hues"]["chrome"] == doc["hues"]["highlight"], name


@pytest.fixture
def builtins(tmp_path, monkeypatch):
    """themes/ with one built-in, dusk, whatever the repo's has."""
    folder = tmp_path / "themes"
    folder.mkdir()
    shutil.copy(REPO / "themes/schema.toml", folder)
    (folder / "dusk.toml").write_text(MINE.replace('id = "mine"', 'id = "dusk"'))
    monkeypatch.setattr(themes, "folder", lambda: folder)
    return folder


def listed(c, headers) -> dict:
    """Your themes as ListThemes gives them."""
    r = c.get("/v1/me/themes", headers=headers)
    assert r.status_code == 200, r.text
    return r.json()


def ids(c, headers) -> list[str]:
    return [t["id"] for t in listed(c, headers).get("themes", [])]


def put(c, headers, theme_id: str, version: int, toml: str):
    return c.patch(f"/v1/me/themes/{theme_id}", headers=headers, json={"version": version, "toml": toml})


def delete(c, headers, theme_id: str, version: int):
    return c.delete(f"/v1/me/themes/{theme_id}", headers=headers, params={"version": version})


def test_themes_are_put_checked_versioned_and_reach_only_their_own_apps(env, builtins):  # noqa: F811
    c, james = env["client"], env["james"]
    none = listed(c, james)
    assert not {"themes", "version", "updatedAt", "updatedBy"} & set(none), none     # version 0, none yet
    cursor = c.get("/v1/workspaces/ws_1/events", headers=james).json()["next"]["id"]
    r = put(c, james, "mine", 0, MINE)
    assert r.status_code == 200, r.text
    got = r.json()
    assert got["version"] == 1 and got["theme"]["id"] == "mine" and got["theme"]["toml"] == MINE
    assert got["theme"]["updatedAt"]
    now = listed(c, james)
    assert [(t["id"], t["toml"]) for t in now["themes"]] == [("mine", MINE)] and now["version"] == 1
    assert now["updatedBy"] == {"id": {m["handle"]: m["id"] for m in now["linked"]["members"]}["james"], "name": "james"}
    # another device with the old version: 409, with what's there now
    stale = put(c, james, "mine", 0, MINE.replace("Mine", "Ours"))
    assert stale.status_code == 409 and stale.json()["error"]["code"] == "conflict"
    assert stale.json()["error"]["current"]["version"] == 1
    assert stale.json()["error"]["current"]["themes"][0]["toml"] == MINE
    # the same file again changes nothing: no new version, event or audit row
    same = put(c, james, "mine", 1, MINE)
    assert same.status_code == 200 and same.json()["version"] == 1

    events = c.get("/v1/workspaces/ws_1/events", params={"after": cursor}, headers=james).json()["events"]
    [e] = [e for e in events if "themesUpdated" in e]
    assert e["themesUpdated"] == {"version": 1} and "thread" not in e
    olive = make_token(env["data"], "olive", "member", "human")
    theirs = c.get("/v1/workspaces/ws_1/events", params={"after": cursor}, headers=olive).json().get("events", [])
    assert not [e for e in theirs if "themesUpdated" in e]
    assert ids(c, olive) == []                                                     # theirs are their own

    # a second one, then the first deleted
    r = put(c, james, "ours", 1, MINE.replace('id = "mine"', 'id = "ours"'))
    assert r.status_code == 200 and ids(c, james) == ["mine", "ours"]
    r = delete(c, james, "mine", 2)
    assert r.status_code == 200, r.text
    assert r.json() == {"version": 3} and ids(c, james) == ["ours"]
    assert delete(c, james, "mine", 2).status_code == 409
    gone = delete(c, james, "mine", 3)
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

    def put_one(theme_id, text):
        return put(c, james, theme_id, 0, text)

    r = put_one("mine", MINE.replace('accent = "#FF2E97"', 'accent = "#FF2E9"'))
    assert r.status_code == 400 and r.json()["error"]["code"] == "invalid_request"
    err = r.json()["error"]
    assert err["message"].startswith("mine.toml: line 19: hues.accent: is a colour"), err["message"]
    assert err["problems"] == [{"path": "hues.accent", "line": 19, "message": err["problems"][0]["message"]}]
    r = put_one("mine", MINE.replace('scheme = "dark"\norder = 120', 'scheme = "dim"\norder = "first"'))
    assert "(and 1 more)" in r.json()["error"]["message"] and len(r.json()["error"]["problems"]) == 2
    r = put_one("mine", MINE.replace('accent = "#FF2E97"', "accent = "))
    assert r.status_code == 400 and "line 19: isn't TOML" in r.json()["error"]["message"]
    # the file's id is its name
    r = put_one("yours", MINE)
    assert r.status_code == 400 and "is 'mine', but this is 'yours'" in r.json()["error"]["message"]
    assert r.json()["error"]["problems"][0]["line"] == 5
    # a built-in's id is a built-in's
    r = put_one("dusk", MINE.replace('id = "mine"', 'id = "dusk"'))
    assert r.status_code == 400 and "dusk is a built-in theme's" in r.json()["error"]["message"]
    assert "pointman themes new my-dusk --from dusk" in r.json()["error"]["message"]
    # an id that isn't one, and a file too big
    assert put_one("Mine", MINE.replace('"mine"', '"Mine"')).status_code == 422      # the schema's no
    r = put_one("mine", MINE + "\n# " + "x" * themes.MAX_BYTES)          # UpdateThemeRequest's max_len: the schema's 422
    assert r.status_code == 422 and r.json()["error"]["code"] == "invalid_request"
    r = put_one("mine", MINE + "\n# " + "é" * (themes.MAX_BYTES // 2))     # under 64 K characters, over 64 KB
    assert r.status_code == 400 and "at most 64 KB" in r.json()["error"]["message"]
    assert "version" not in listed(c, james)


def bind(conn, token_name: str, machine: str, approved_by: str | None):
    token_id = conn.execute("SELECT id FROM tokens WHERE name = ?", (token_name,)).fetchone()[0]
    n = names.machine_number(conn, machine)
    conn.execute("INSERT INTO node_machines (token_id, machine_id, bound_at) VALUES (?, ?, ?)",
                 (token_id, n, time.time()))
    conn.execute("""INSERT INTO machine_keys (machine_id, public_key, token_name, updated_at, approved_key, approved_by,
                                              approved_token_name)
                    VALUES (?, 'k', ?, ?, 'k', ?, ?)""", (n, token_name, time.time(), approved_by, token_name))


def test_a_node_keeps_the_themes_of_who_approved_its_machine(env, builtins):  # noqa: F811
    c, james, mac = env["client"], env["james"], env["mac"]
    assert c.get("/v1/node/themes", headers=mac).status_code == 404       # not bound to a machine yet
    assert c.get("/v1/node/themes", headers=james).status_code == 403     # a person's token isn't a node's
    conn = db.connect(env["data"] / "board.db")
    bind(conn, "mac", "studio", "james")
    assert c.get("/v1/node/themes", headers=mac).json()["version"] == 0
    r = c.put("/v1/node/themes/mine", headers=mac, json={"version": 0, "toml": MINE})     # saved in the folder
    assert r.status_code == 200 and r.json()["updated_by"] == "james"
    assert ids(c, james) == ["mine"]
    r = c.put("/v1/node/themes/mine", headers=mac, json={"version": 0, "toml": MINE})
    assert r.status_code == 409 and r.json()["error"]["current"]["version"] == 1
    r = c.put("/v1/node/themes/dusk", headers=mac, json={"version": 1, "toml": MINE.replace('"mine"', '"dusk"')})
    assert r.status_code == 400 and r.json()["error"]["problems"][0]["path"] == "theme.id"
    r = c.request("DELETE", "/v1/node/themes/mine", headers=mac, json={"version": 1})    # taken out of it
    assert r.status_code == 200 and r.json()["themes"] == []
    assert listed(c, james)["version"] == 2
    assert not any(p.startswith("/v1/node") for p in c.get("/v1/openapi.json").json()["paths"])
    spec = c.get("/v1/openapi.json").json()["paths"]
    assert {"get"} <= set(spec["/v1/me/themes"]) and {"patch", "delete"} <= set(spec["/v1/me/themes/{theme.id}"])


@pytest.fixture
def nodes(env):  # noqa: F811
    """Three fake nodes on the stream: mac's on studio (james approved its key), box's on olivebox (olive's), and an
    intruder that says it's on studio too, though studio's key came with mac's token. Their frames by token."""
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
    for i, (machine, token) in enumerate((("studio", "mac"), ("olivebox", "box"), ("studio", "intruder"))):
        streams.nodes[f"conn-{i}"] = stream.Node(conn_id=f"conn-{i}", name=f"{machine}-rs", machine=machine,
                                                 version="0.2.0", protocol=1, kinds=[], token_name=token,
                                                 send=sender(token))
    yield frames
    streams.nodes.clear()


def frames_become(frames: dict, want: dict) -> dict:
    """The frames, once they are `want` or 5 s have gone: they come from the change feed, after the write."""
    end = time.monotonic() + 5
    while frames != want and time.monotonic() < end:
        time.sleep(0.05)
    return frames


def test_a_change_is_a_frame_to_the_nodes_of_their_machines_only(env, builtins, nodes):  # noqa: F811
    c, james = env["client"], env["james"]
    assert put(c, james, "mine", 0, MINE).status_code == 200
    assert put(c, james, "mine", 1, MINE).status_code == 200
    assert delete(c, james, "mine", 1).status_code == 200
    # app.toml's frame goes the same way ([6400]: it went by approved_by alone)
    r = c.patch("/v1/me/config", headers=james, json={"version": 0, "values": {"app.panes.agents": False}})
    assert r.status_code == 200, r.text
    want = {"mac": [{"t": "themes", "version": 1}, {"t": "themes", "version": 2}, {"t": "config", "version": 1}],
            "box": [], "intruder": []}
    assert frames_become(nodes, want) == want


def test_a_change_another_process_writes_reaches_the_nodes_too(env, nodes):  # noqa: F811
    """The frames come from the change feed, not the handler: a row written straight into the database (another core
    on the same Postgres, the Rust one) is a frame to the same nodes."""
    conn = db.connect(env["data"] / "board.db")
    james = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    conn.execute("INSERT INTO person_config (member_id, version, config, updated_at) VALUES (?, 7, '{}', ?)",
                 (james, time.time()))
    conn.execute("INSERT INTO person_themes (member_id, version, updated_at) VALUES (?, 3, ?)", (james, time.time()))
    want = {"mac": [{"t": "config", "version": 7}, {"t": "themes", "version": 3}], "box": [], "intruder": []}
    assert frames_become(nodes, want) == want


def test_only_the_token_that_sent_a_machines_key_speaks_for_its_person(env, builtins):  # noqa: F811
    """MB-382's review (5827 [6370]): a token binds to whichever machine name it says first, so a second node
    token saying "studio" could read and delete james's themes and settings, the audit naming james."""
    c, james, mac = env["client"], env["james"], env["mac"]
    intruder = make_token(env["data"], "intruder", "daemon", "agent")
    conn = db.connect(env["data"] / "board.db")
    bind(conn, "mac", "studio", "james")
    token_id = conn.execute("SELECT id FROM tokens WHERE name = 'intruder'").fetchone()[0]
    conn.execute("INSERT INTO node_machines (token_id, machine_id, bound_at) VALUES (?, ?, ?)",
                 (token_id, names.machine_number(conn, "studio"), time.time()))
    assert put(c, james, "mine", 0, MINE).status_code == 200
    for method, path, body in (("GET", "/v1/node/themes", None),
                               ("PUT", "/v1/node/themes/ours", {"version": 1, "toml": MINE.replace('"mine"', '"ours"')}),
                               ("DELETE", "/v1/node/themes/mine", {"version": 1}),
                               ("GET", "/v1/node/config", None),
                               ("PUT", "/v1/node/config", {"version": 0, "values": {"app.panes.agents": False}})):
        r = c.request(method, path, headers=intruder, json=body)
        assert r.status_code == 403 and "came with another node's token" in r.json()["error"]["message"], (path, r.text)
    assert ids(c, james) == ["mine"]
    assert "version" not in c.get("/v1/me/config", headers=james).json()["config"]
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
    r = put(c, james, "mine", 0, deep)
    assert r.status_code == 400 and "nested too deep" in r.json()["error"]["message"], r.text
    # JSON's \ud800 is a lone surrogate: no UTF-8 for it, nor Postgres. Reading UpdateThemeRequest turns it away (a
    # 400), and the check would too
    lone = MINE.replace('name = "Mine"', 'name = "Mine \ud800"')
    r = c.patch("/v1/me/themes/mine", headers={**james, "content-type": "application/json"},
                content=json.dumps({"version": 0, "toml": lone}))
    assert r.status_code == 400 and r.json()["error"]["code"] == "invalid_request", r.text
    assert "lone surrogate" in themes.check_theme("mine", lone)[0].message
    assert "version" not in listed(c, james)


def test_a_persons_themes_fit_in_one_answer_to_a_node(env, builtins):  # noqa: F811
    """MB-382's review ([6370], [6400]): a person's whole list goes to a node in one stream frame, which core
    writes with \\u escapes (stream.py's json.dumps): up to 3 × the UTF-8. 50 themes at most, each at most
    64 KB (UpdateThemeRequest says so too), and 2 MiB in all, so the worst case, all 2-byte characters, still fits."""
    from messageboard.server import stream as core_stream

    c, james = env["client"], env["james"]
    conn = db.connect(env["data"] / "board.db")
    me = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    n = 0
    while True:
        theme_id = f"t{n:02d}"
        text = MINE.replace('id = "mine"', f'id = "{theme_id}"')
        text += "# " + "é" * ((themes.MAX_BYTES - len(text.encode()) - 3) // 2) + "\n"
        assert len(text.encode()) <= themes.MAX_BYTES
        try:
            themes.save(conn, me, n, theme_id, text, me)
        except themes.Refused as e:
            assert e.status == 400 and "over the 2 MB there can be" in e.message, e.message
            break
        n += 1
    assert n * themes.MAX_BYTES <= themes.MAX_TOTAL < (n + 1) * themes.MAX_BYTES
    r = c.get("/v1/me/themes", headers=james)
    frame = json.dumps({"t": "reply", "id": 1, "status": 200, "body": r.json()}, separators=(",", ":"))
    assert len(r.content) < core_stream.MAX_REPLY and len(frame) < core_stream.MAX_REPLY, (len(r.content), len(frame))
    assert len(frame) > 2.5 * len(r.content)        # the escapes, as the stream writes them
    # a theme changed to the same size fits; one bigger, over the total, doesn't
    same = put(c, james, "t00", n, text.replace('id = "t%02d"' % n, 'id = "t00"'))
    assert same.status_code == 200, same.text
    r = put(c, james, "t00", themes.MAX_THEMES, "#" * (themes.MAX_BYTES + 1))
    assert r.status_code == 422 and "toml" in r.json()["error"]["message"], r.text


def test_fifty_themes_at_most(env, builtins):  # noqa: F811
    c, james = env["client"], env["james"]
    conn = db.connect(env["data"] / "board.db")
    me = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    for n in range(themes.MAX_THEMES):
        themes.save(conn, me, n, f"t{n:02d}", MINE.replace('id = "mine"', f'id = "t{n:02d}"'), me)
    r = put(c, james, "one-more", themes.MAX_THEMES, MINE.replace('"mine"', '"one-more"'))
    assert r.status_code == 400 and f"you have {themes.MAX_THEMES} themes" in r.json()["error"]["message"]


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


def test_a_key_sent_with_another_token_needs_approving_again(env, builtins):  # noqa: F811
    """MB-382's review ([6400]): owner() went by machine_keys.token_name, whoever sent the latest key, so another
    node token could send studio's approved key again and take its person's themes and settings with no approval
    asked. The token is kept at approval; a key from another token, the same key or a new one, is a change to
    approve again, and until then only the approved token speaks for studio."""
    import base64
    import os

    from messageboard.server import vault

    c, james, mac = env["client"], env["james"], env["mac"]
    intruder = make_token(env["data"], "intruder", "daemon", "agent")
    conn = db.connect(env["data"] / "board.db")
    key = base64.b64encode(os.urandom(32)).decode()

    def send(headers, public):
        r = c.put("/api/agent/machine-key", headers=headers, json={"machine": "studio", "public_key": public})
        assert r.status_code == 200, r.text
        return r.json()["status"]

    def asked():
        return conn.execute("SELECT count(*) FROM messages WHERE body LIKE '🔑 **studio**%'").fetchone()[0]

    assert send(mac, key) == "pending"
    with db.transaction(conn):
        vault.approve(conn, "studio", "james")
    assert send(mac, key) == "approved"
    before = asked()
    for public, said in ((key, "the approved key again"), (base64.b64encode(os.urandom(32)).decode(), "a new key")):
        assert send(intruder, public) == "changed", said
        for path in ("/v1/node/themes", "/v1/node/config"):
            r = c.get(path, headers=intruder)
            assert r.status_code == 403 and "approved key came with another node's token" in r.text, (said, path)
            assert c.get(path, headers=mac).status_code == 200, (said, path)
    assert asked() == before + 2, "each asks the owner to approve it"
    # the Mac sends its own again: approved as before
    assert send(mac, key) == "approved"
    # a person approves the intruder's: then it speaks for studio, and the Mac doesn't
    send(intruder, key)
    with db.transaction(conn):
        vault.approve(conn, "studio", "james")
    assert c.get("/v1/node/themes", headers=intruder).status_code == 200
    assert c.get("/v1/node/themes", headers=mac).status_code == 403
    # turning a change down puts back the approved token too
    send(mac, key)
    with db.transaction(conn):
        vault.reject(conn, "studio")
    assert conn.execute("SELECT token_name FROM machine_keys WHERE machine_id = (SELECT id FROM machines WHERE name = 'studio')").fetchone()[0] == "intruder"


def test_the_old_column_goes(env, builtins):  # noqa: F811
    """[6400]: 9653467e kept a person's themes in one JSON column, `themes`, NOT NULL. Anywhere that ran it, the
    schema drops it, or every save would fail."""
    from messageboard.server import pg

    conn = db.connect(env["data"] / "board.db")
    me = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    conn.execute("ALTER TABLE person_themes ADD COLUMN themes text NOT NULL")
    with pytest.raises(Exception):
        themes.save(conn, me, 0, "mine", MINE, me)
    line = next(s for s in pg.SCHEMA.split(";") if "DROP COLUMN IF EXISTS themes" in s)
    conn.execute(line)
    assert themes.save(conn, me, 0, "mine", MINE, me)["version"] == 1
