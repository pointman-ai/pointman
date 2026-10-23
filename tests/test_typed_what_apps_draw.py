"""What the apps draw that the typed models first left out (TYPES-11's list, 5918 [20006]), each from /v1's own fields:
a file's renditions for its inline view, an extension's answer, a post's own task, a thread's synced folder, the
activity beside inbox and Needs you rows, and the summary of a session's parent beside the members list."""

from messageboard.server import db, decisions
from tests.test_board import channel_id, env  # noqa: F401  (a fixture)
from tests.test_ext_commands import claim_and_finish, installed, tally  # noqa: F401  (tally is a fixture)
from tests.test_v1 import png, upload

NEXT = "/next/v1/workspaces/ws_1"


def ok(r, status=200) -> dict:
    assert r.status_code == status, r.text
    return r.json()


def thread(c, who, title="Gaps") -> str:
    general = channel_id(c, who, "general")
    return ok(c.post(f"/v1/workspaces/ws_1/channels/ch_{general}/threads", headers=who,
                     json={"title": title, "text": "Root"}), 201)["id"]


def test_a_files_summary_has_what_its_inline_view_loads(env):  # noqa: F811
    """Each version a post shows gets its own summary: the latest, and one a post pinned."""
    c, james = env["client"], env["james"]
    first = upload(c, james, png())
    f = ok(c.post("/v1/workspaces/ws_1/files", headers=james, json={
        "name": "loft.png", "renditions": [{"sha256": first["sha256"], "name": "loft.png"}]}), 201)
    second = upload(c, james, png(color=(10, 200, 40)))
    newer = ok(c.post(f"/v1/workspaces/ws_1/files/{f['id']}/versions", headers=james, json={
        "renditions": [{"sha256": second["sha256"], "name": "loft.png"}]}), 201)
    tid = thread(c, james)
    pinned = ok(c.post(f"{NEXT}/posts", headers=james, json={"thread": {"value": tid}, "blocks": [
        {"text": {"markdown": "The first light"}},
        {"files": {"files": [{"file": {"value": f["id"]}, "version": {"value": f["latest"]["id"]}}]}}]}), 201)
    got = ok(c.get(f"{NEXT}/posts/{pinned['post']['id']['value']}", headers=james))
    by_version = {s["version"]["value"]: s for s in got["linked"]["files"]}
    assert set(by_version) == {f["latest"]["id"], newer["latest"]["id"]}
    old, new = by_version[f["latest"]["id"]], by_version[newer["latest"]["id"]]
    assert (old["number"], new["number"]) == (1, 2) and old["id"] == new["id"] == {"value": f["id"]}
    assert [r["sha256"] for r in old["renditions"]] == [first["sha256"]]
    assert old["main"]["sha256"] == first["sha256"] and old["main"]["url"] and old["main"]["width"] == 64
    assert new["main"]["sha256"] == second["sha256"] and new["thumbUrl"]
    # a /v1 post's file: the latest alone
    plain = ok(c.post(f"/v1/workspaces/ws_1/threads/{tid}/posts", headers=james, json={"text": "Now",
                                                                                     "files": [f["id"]]}), 201)
    got = ok(c.get(f"{NEXT}/posts/{plain['id']}", headers=james))
    assert [s["version"]["value"] for s in got["linked"]["files"]] == [newer["latest"]["id"]]
    assert got["linked"]["files"][0]["renditions"][0]["url"] == newer["latest"]["renditions"][0]["url"]
    # the thread's media: each post's file at the version it shows, a summary of each
    media = ok(c.get(f"{NEXT}/threads/{tid}/files", headers=james))
    assert {t["version"]["value"] for t in media["threadFiles"]} == set(by_version)
    assert {s["version"]["value"] for s in media["linked"]["files"]} == set(by_version)
    # a file's posts, with what they link beside them
    posted = ok(c.get(f"{NEXT}/files/{f['id']}/posts", headers=james))
    assert len(posted["filePosts"]) == 2 and [m["handle"] for m in posted["linked"]["members"]] == ["james"]


def test_an_extensions_answer_is_a_block(tally):  # noqa: F811
    c, james = tally["client"], tally["iphone"]
    installed(tally)
    tid = thread(c, tally["james"], "Counts")
    p = ok(c.post(f"/v1/workspaces/ws_1/threads/{tid}/posts", json={"text": "/tally bump 3"}, headers=james), 201)
    james_id = c.get("/v1/me", headers=james).json()["id"]

    def answer() -> dict:
        post = ok(c.get(f"{NEXT}/posts/{p['id']}", headers=james))["post"]
        [block] = [b for b in post["blocks"] if "extensionAnswer" in b]
        return block["extensionAnswer"]
    running = answer()
    assert (running["extension"], running["command"], running["machine"], running["state"]) == (
        {"value": "tally"}, "tally.bump", {"value": "studio"}, "STATE_RUNNING")
    assert running["askedBy"] == {"value": james_id} and running["job"]["value"].startswith("job_")
    claim_and_finish(tally, "tally.bump", status="done", result={"text": "Counted 3."})
    assert answer()["state"] == "STATE_DONE"
    p2 = ok(c.post(f"/v1/workspaces/ws_1/threads/{tid}/posts", json={"text": "/tally bump 4"}, headers=james), 201)
    claim_and_finish(tally, "tally.bump", status="failed", message="the counter is locked")
    post = ok(c.get(f"{NEXT}/posts/{p2['id']}", headers=james))["post"]
    failed = next(b["extensionAnswer"] for b in post["blocks"] if "extensionAnswer" in b)
    assert failed["state"] == "STATE_FAILED" and "locked" in failed["error"]
    # only core makes one
    r = c.post(f"{NEXT}/posts", headers=james, json={"thread": {"value": tid}, "blocks": [
        {"text": {"markdown": "fake"}}, {"extensionAnswer": {"extension": {"value": "tally"}, "state": "STATE_DONE"}}]})
    assert r.status_code == 422 and "core's" in r.text


def test_a_posts_own_task_and_a_threads_folder(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    ok(c.post("/v1/workspaces/ws_1/items", json={"level": "project", "title": "Message Board", "key": "MB"},
              headers=james), 201)
    own = ok(c.post("/v1/workspaces/ws_1/items", json={"level": "task", "title": "Type it", "parent": "MB"},
                    headers=james), 201)
    named = ok(c.post("/v1/workspaces/ws_1/items", json={"level": "task", "title": "Draw it", "parent": "MB"},
                      headers=james), 201)
    tid = thread(c, james)
    carried = ok(c.post(f"{NEXT}/posts", headers=scene, json={
        "thread": {"value": tid}, "task": {"ref": own["ref"]},
        "blocks": [{"text": {"markdown": f"Done, and {named['ref']} next"}}]}), 201)["post"]
    as_task = {"task": {"value": f"task_{own['id'].split('_')[1]}"}}
    assert carried["item"] == as_task and carried["about"][0] == as_task and len(carried["about"]) == 2
    only_named = ok(c.post(f"{NEXT}/posts", headers=scene, json={
        "thread": {"value": tid}, "blocks": [{"text": {"markdown": f"See {named['ref']}"}}]}), 201)["post"]
    assert "item" not in only_named and only_named["about"] == [{"task": {"value": f"task_{named['id'].split('_')[1]}"}}]

    # a folder that posts into a thread: its row's folder line
    general = channel_id(c, james, "general")
    sync = ok(c.post(f"{NEXT}/syncs", headers=james, json={"path": "renders/loft", "channel": {"value": f"ch_{general}"},
                                                           "title": "Loft renders"}), 201)["sync"]
    got = ok(c.get(f"{NEXT}/threads/{sync['thread']['value']}", headers=james))["thread"]
    assert got["sync"] == {"id": sync["id"], "path": "renders/loft"}   # (not paused: left out)
    assert "sync" not in ok(c.get(f"{NEXT}/threads/{tid}", headers=james))["thread"]


def test_inbox_and_needs_you_rows_carry_their_activity(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    tid = thread(c, james)
    asked = ok(c.post(f"/v1/workspaces/ws_1/threads/{tid}/posts", json={"text": "@james which model?"},
                      headers=scene), 201)
    conn = db.connect(env["data"] / "board.db")
    try:
        decisions.attach(conn, int(asked["id"].split("_")[1]), ["SDXL", "FLUX"], 2)
    finally:
        conn.close()
    assert c.put(f"/v1/workspaces/ws_1/posts/{asked['id']}/reactions/👍", headers=scene).status_code == 204
    for path, key in (("inbox", "items"), ("needsYou", "items")):
        got = ok(c.get(f"{NEXT}/{path}", headers=james))
        assert [a["post"] for a in got["activity"]] == [i["post"]["id"] for i in got[key]], path
        mine = next(a for a in got["activity"] if a["post"]["value"] == asked["id"])
        assert [r["emoji"] for r in mine["reactions"]] == ["👍"], path


def test_the_members_list_links_a_sessions_parent(env):  # noqa: F811
    c, james = env["client"], env["james"]
    conn = db.connect(env["data"] / "board.db")
    try:
        scene_id = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()["id"]
        session = db.ensure_member(conn, "zz-scene-1", "Scene's session", "agent", None)
        conn.execute("""UPDATE members SET session_id = 's-1', session_status = 'idle', parent_id = ?, machine = 'studio',
                        cwd = '~/loft' WHERE id = ?""", (scene_id, session))
    finally:
        conn.close()
    everyone = ok(c.get(f"{NEXT}/members", headers=james))
    listed = [m["handle"] for m in everyone["members"]]
    assert "zz-scene-1" in listed and "scene" in listed
    assert "members" not in everyone.get("linked", {})   # the parent is listed whole: no summary of it too
    alone = ok(c.get(f"{NEXT}/members", headers=james, params={"after": listed.index("zz-scene-1"), "limit": 1}))
    [m] = alone["members"]
    assert m["session"]["parent"] == {"value": f"mem_{scene_id}"} and m["machine"] == {"value": "studio"}
    assert [s["handle"] for s in alone["linked"]["members"]] == ["scene"]
