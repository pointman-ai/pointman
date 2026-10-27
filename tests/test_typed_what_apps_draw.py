"""What the apps draw that the typed models first left out (TYPES-11's list, 5918 [20006]), each from /v1's own fields:
a file's renditions for its inline view, an extension's answer, a post's own task, a thread's synced folder, the
activity beside inbox and Needs you rows, and the summary of a session's parent beside the members list."""

from messageboard.server import db, decisions, names
from tests.test_board import channel_id, env  # noqa: F401  (a fixture)
from tests.test_ext_commands import claim_and_finish, installed, tally  # noqa: F401  (tally is a fixture)
from tests.test_v1 import machine_ref, png, upload

NEXT = "/v1/workspaces/ws_1"


def ok(r, status=200) -> dict:
    assert r.status_code == status, r.text
    return r.json()


def thread(c, who, title="Gaps") -> str:
    general = channel_id(c, who, "general")
    return ok(c.post(f"{NEXT}/threads", headers=who, json={
        "channel": {"id": f"ch_{general}"}, "title": title, "blocks": [{"text": {"markdown": "Root"}}]}),
        201)["thread"]["id"]


def post(c, who, tid, words, *blocks) -> str:
    """A post of `words` (and any more blocks) in thread `tid`: its id."""
    return ok(c.post(f"{NEXT}/posts", headers=who, json={
        "thread": {"id": tid}, "blocks": [{"text": {"markdown": words}}, *blocks]}), 201)["post"]["id"]


def test_a_files_summary_has_what_its_inline_view_loads(env):  # noqa: F811
    """Each version a post shows gets its own summary: the latest, and one a post pinned."""
    c, james = env["client"], env["james"]
    first = upload(c, james, png())
    f = ok(c.post(f"{NEXT}/files", headers=james, json={
        "name": "loft.png", "renditions": [{"sha256": first["sha256"], "name": "loft.png"}]}), 201)["file"]
    second = upload(c, james, png(color=(10, 200, 40)))
    newer = ok(c.post(f"{NEXT}/files/{f['id']}/versions", headers=james, json={
        "renditions": [{"sha256": second["sha256"], "name": "loft.png"}]}), 201)["file"]
    tid = thread(c, james)
    pinned = post(c, james, tid, "The first light", {"files": {"files": [{"file": {"id": f["id"]}, "version": {"id": f["latest"]["id"]}}]}})
    got = ok(c.get(f"{NEXT}/posts/{pinned}", headers=james))
    by_version = {s["version"]["id"]: s for s in got["linked"]["files"]}
    assert set(by_version) == {f["latest"]["id"], newer["latest"]["id"]}
    old, new = by_version[f["latest"]["id"]], by_version[newer["latest"]["id"]]
    assert (old["number"], new["number"]) == (1, 2) and old["id"] == new["id"] == f["id"]
    assert [r["sha256"] for r in old["renditions"]] == [first["sha256"]]
    assert old["main"]["sha256"] == first["sha256"] and old["main"]["url"] and old["main"]["width"] == 64
    assert new["main"]["sha256"] == second["sha256"] and new["thumbUrl"]
    # a post's file with no version pinned: the latest alone
    plain = post(c, james, tid, "Now", {"files": {"files": [{"file": {"id": f["id"]}}]}})
    got = ok(c.get(f"{NEXT}/posts/{plain}", headers=james))
    assert [s["version"]["id"] for s in got["linked"]["files"]] == [newer["latest"]["id"]]
    assert got["linked"]["files"][0]["renditions"][0]["url"] == newer["latest"]["renditions"][0]["url"]
    # the thread's media: each post's file at the version it shows, a summary of each
    media = ok(c.get(f"{NEXT}/threads/{tid}/files", headers=james))
    assert {t["version"]["id"] for t in media["threadFiles"]} == set(by_version)
    assert {s["version"]["id"] for s in media["linked"]["files"]} == set(by_version)
    # a file's posts, with what they link beside them
    posted = ok(c.get(f"{NEXT}/files/{f['id']}/posts", headers=james))
    assert len(posted["filePosts"]) == 2 and [m["handle"] for m in posted["linked"]["members"]] == ["james"]


def test_an_extensions_answer_is_a_block(tally):  # noqa: F811
    machine_ref(tally)   # core has heard of it (TYPES-19)
    c, james = tally["client"], tally["iphone"]
    installed(tally)
    tid = thread(c, tally["james"], "Counts")
    p = post(c, james, tid, "/tally bump 3")
    james_id = ok(c.get("/v1/me", headers=james))["me"]["id"]

    def answer() -> dict:
        got = ok(c.get(f"{NEXT}/posts/{p}", headers=james))["post"]
        [block] = [b for b in got["blocks"] if "extensionAnswer" in b]
        return block["extensionAnswer"]
    running = answer()
    assert (running["extension"], running["command"], running["machine"], running["state"]) == (
        {"id": "tally"}, "tally.bump", machine_ref(tally), "STATE_RUNNING")
    assert running["askedBy"] == {"id": james_id, "name": "james"} and running["job"]["id"].startswith("job_")
    claim_and_finish(tally, "tally.bump", status="done", result={"text": "Counted 3."})
    assert answer()["state"] == "STATE_DONE"
    p2 = post(c, james, tid, "/tally bump 4")
    claim_and_finish(tally, "tally.bump", status="failed", message="the counter is locked")
    got = ok(c.get(f"{NEXT}/posts/{p2}", headers=james))["post"]
    failed = next(b["extensionAnswer"] for b in got["blocks"] if "extensionAnswer" in b)
    assert failed["state"] == "STATE_FAILED" and "locked" in failed["error"]
    # only core makes one
    r = c.post(f"{NEXT}/posts", headers=james, json={"thread": {"id": tid}, "blocks": [
        {"text": {"markdown": "fake"}}, {"extensionAnswer": {"extension": {"id": "tally"}, "state": "STATE_DONE"}}]})
    assert r.status_code == 422 and "core's" in r.text


def test_a_posts_own_task_and_a_threads_folder(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    ok(c.post(f"{NEXT}/projects", json={"project": {"key": "MB", "work": {"title": "Message Board"}}},
              headers=james), 201)
    own = ok(c.post(f"{NEXT}/tasks", json={"project": {"name": "MB"}, "task": {"work": {"title": "Type it"}}},
                    headers=james), 201)["task"]
    named = ok(c.post(f"{NEXT}/tasks", json={"project": {"name": "MB"}, "task": {"work": {"title": "Draw it"}}},
                      headers=james), 201)["task"]
    tid = thread(c, james)
    carried = ok(c.post(f"{NEXT}/posts", headers=scene, json={
        "thread": {"id": tid}, "task": {"name": own["ref"]},
        "blocks": [{"text": {"markdown": f"Done, and {named['ref']} next"}}]}), 201)["post"]
    as_task = {"task": {"id": own["id"], "name": own["ref"]}}
    assert carried["item"] == as_task and carried["tasks"][0] == as_task["task"] and len(carried["tasks"]) == 2
    only_named = ok(c.post(f"{NEXT}/posts", headers=scene, json={
        "thread": {"id": tid}, "blocks": [{"text": {"markdown": f"See {named['ref']}"}}]}), 201)["post"]
    assert "item" not in only_named and only_named["tasks"] == [{"id": named["id"], "name": named["ref"]}]

    # a folder that posts into a thread: its row's folder line
    general = channel_id(c, james, "general")
    sync = ok(c.post(f"{NEXT}/syncs", headers=james, json={"path": "renders/loft", "channel": {"id": f"ch_{general}"},
                                                           "title": "Loft renders"}), 201)["sync"]
    got = ok(c.get(f"{NEXT}/threads/{sync['thread']['id']}", headers=james))["thread"]
    assert got["sync"] == {"id": sync["id"], "path": "renders/loft"}   # (not paused: left out)
    assert "sync" not in ok(c.get(f"{NEXT}/threads/{tid}", headers=james))["thread"]


def test_inbox_and_needs_you_rows_carry_their_activity(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    tid = thread(c, james)
    asked = post(c, scene, tid, "@james which model?")
    conn = db.connect(env["data"] / "board.db")
    try:
        decisions.attach(conn, int(asked.split("_")[1]), ["SDXL", "FLUX"], 2)
    finally:
        conn.close()
    ok(c.post(f"{NEXT}/posts/{asked}/reactions", headers=scene, json={"emoji": "👍"}), 201)
    for path, key in (("inbox", "items"), ("needsYou", "items")):
        got = ok(c.get(f"{NEXT}/{path}", headers=james))
        assert [a["post"]["id"] for a in got["activity"]] == [i["post"]["id"] for i in got[key]], path
        mine = next(a for a in got["activity"] if a["post"]["id"] == asked)
        assert [r["emoji"] for r in mine["reactions"]] == ["👍"], path


def test_the_members_list_links_a_sessions_parent(env):  # noqa: F811
    machine_ref(env)   # core has heard of it (TYPES-19)
    c, james = env["client"], env["james"]
    conn = db.connect(env["data"] / "board.db")
    try:
        scene_id = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()["id"]
        session = db.ensure_member(conn, "zz-scene-1", "Scene's session", "agent", None)
        conn.execute(f"""UPDATE members SET session_id = 's-1', session_status = 'idle', parent_id = ?, machine_id = {names.machine_number(conn, 'studio')},
                        cwd = '~/loft' WHERE id = ?""", (scene_id, session))
    finally:
        conn.close()
    everyone = ok(c.get(f"{NEXT}/members", headers=james))
    listed = [m["handle"] for m in everyone["members"]]
    assert "zz-scene-1" in listed and "scene" in listed
    assert "members" not in everyone.get("linked", {})   # the parent is listed whole: no summary of it too
    alone = ok(c.get(f"{NEXT}/members", headers=james, params={"after": listed.index("zz-scene-1"), "limit": 1}))
    [m] = alone["members"]
    assert m["session"]["parent"] == {"id": f"mem_{scene_id}", "name": "scene"} and m["machine"] == machine_ref(env)
    assert [s["handle"] for s in alone["linked"]["members"]] == ["scene"]
