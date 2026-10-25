"""References in text (text_refs.py, docs/dev/references.md; MB-613): found when a post is written or edited, stored
as UTF-16 spans, and sent with the post as TextRefs beside it (PostActivity.refs), their summaries in Linked."""

import json

from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_replies import ok, say, start

W = "/v1/workspaces/ws_1"


def project(c, who) -> dict:
    return ok(c.post(f"{W}/projects", headers=who, json={"project": {"key": "MB", "work": {"title": "Message Board"}}}),
              201)["project"]


def task(c, who, title, **work) -> dict:
    return ok(c.post(f"{W}/tasks", headers=who, json={"project": {"key": "MB"},
                                                      "task": {"work": {"title": title, **work}}}), 201)["task"]


def read(c, who, post) -> dict:
    """GetPost: the post, what's around it (its refs) and Linked."""
    return ok(c.get(f"{W}/posts/{post['id']['value']}", headers=who))


def edit(c, who, post, words) -> dict:
    return ok(c.patch(f"{W}/posts/{post['id']['value']}", json={"blocks": [{"text": {"markdown": words}}]},
                      headers=who))["post"]


def kind(ref) -> str | None:
    """What a ref names: its object's kind (task, member, post, url…), none when it shows only what was written."""
    return next(iter(ref["object"]), None) if "object" in ref else None


def test_a_posts_references_come_back_as_spans_and_refs(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    project(c, james)
    voice = task(c, james, "Voice picker")
    ref = voice["ref"]
    t = start(c, scene, "Refs", "start")
    n = t["id"]["value"][4:]
    post_at = f"pointman://thread/{n}?post={n}"
    text = (f"🎙 @scene {ref} needs {post_at}, see [the plan](pointman://item/{ref}) and "
            f"https://github.com/pointman-ai/pointman/pull/42. Not `MB-99` or {ref[:-1]}999 or @nobody, "
            f"and [{n}] is a list's citation: three digits at least make a post number.")
    p = say(c, james, t["id"], text)
    got = read(c, james, p)
    refs = got["activity"]["refs"]
    said = [(r["written"], kind(r)) for r in refs]
    assert said == [("@scene", "member"), (ref, "task"), (post_at, "post"),
                    (f"[the plan](pointman://item/{ref})", "task"),
                    ("https://github.com/pointman-ai/pointman/pull/42", "url")], said
    assert all(r["block"] == p["blocks"][0]["id"] and r["state"] == "STATE_OPEN" for r in refs)
    # spans count UTF-16, so the emoji at the start (two units) moves them all by one more than its one code point
    assert (refs[0]["start"], refs[0]["end"]) == (3, 9)
    assert text.encode("utf-16-le")[6:18].decode("utf-16-le") == "@scene"
    assert refs[1]["object"] == {"task": voice["id"]}
    assert [(x["ref"], x["title"]) for x in got["linked"]["tasks"]] == [(ref, "Voice picker")]   # its pill's words
    assert refs[2]["object"] == {"post": {"value": f"post_{n}"}}
    assert refs[4]["object"] == {"url": "https://github.com/pointman-ai/pointman/pull/42"}
    assert refs[4]["label"] == "pointman-ai/pointman#42"                 # its pill's words, where Linked has none
    # an edit finds them again
    edit(c, james, p, "now only @scene")
    assert [(r["start"], r["end"], r["written"]) for r in read(c, james, p)["activity"]["refs"]] == [(9, 15, "@scene")]


def test_a_tasks_body_and_older_posts_get_their_references(env):  # noqa: F811
    from messageboard.server import db, text_refs

    c, james, scene = env["client"], env["james"], env["scene"]
    project(c, james)
    a = task(c, james, "First")
    b = task(c, james, "Second", body=f"after {a['ref']}, ask @scene")

    def body_refs() -> list[dict]:
        return ok(c.get(f"{W}/tasks/{b['ref']}", headers=james))["task"]["work"].get("bodyRefs", [])

    assert [(r["written"], kind(r)) for r in body_refs()] == [(a["ref"], "task"), ("@scene", "member")]
    assert body_refs()[0]["object"] == {"task": a["id"]} and "block" not in body_refs()[0]   # a body has no blocks
    ok(c.patch(f"{W}/tasks/{b['ref']}", json={"changes": {"work": {"body": "nothing now"}}}, headers=james))
    assert body_refs() == []
    # a post from before references were found: none until the backfill reaches it, then its own
    t = start(c, scene, "Old", f"see {a['ref']}")
    conn = db.connect(env["data"] / "board.db")
    try:
        pid = int(t["id"]["value"][4:])
        conn.execute("DELETE FROM text_refs WHERE owner = 'post' AND owner_id = ?", (pid,))
        conn.execute("DELETE FROM text_refs_done WHERE owner = 'post' AND owner_id = ?", (pid,))
        assert text_refs.backfill(conn) >= 1
        assert [r["written"] for r in text_refs.load(conn, "post", [pid])[pid]] == [a["ref"]]
        while text_refs.backfill(conn):
            pass
        assert text_refs.backfill(conn) == 0
    finally:
        conn.close()


def test_a_reference_into_a_dm_shows_nothing_of_it_to_someone_not_in_it(env):  # noqa: F811
    """patchbay, thread 2141 [18970]: a ref is resolved for its reader. One to a DM's post, thread or a deleted channel
    gives someone outside it only what was written: no object, no summary."""
    c, james, editor = env["client"], env["james"], env["editor"]
    dm = ok(c.post(f"{W}/dms:open", json={"members": [{"handle": "@scene"}]}, headers=james))["channel"]["id"]["value"]
    secret = start(c, james, "Salary talk", "between us", channel=dm)
    gone = ok(c.post(f"{W}/channels", json={"name": "old-room"}, headers=james), 201)["channel"]["id"]["value"]
    assert ok(c.delete(f"{W}/channels/{gone}", headers=james)) == {}
    tid = secret["id"]["value"][4:]
    text = f"as I said in pointman://thread/{tid}?post={tid} and pointman://thread/{tid}, ask in #old-room"
    t = start(c, james, "Pay", text)

    def read_as(who) -> tuple[list[dict], dict]:
        body = ok(c.get(f"{W}/posts", params={"thread": t["id"]["value"]}, headers=who))
        return body["activity"][0]["refs"], body

    outside, body = read_as(editor)
    assert [(r["written"], r["state"]) for r in outside][:2] == [
        (f"pointman://thread/{tid}?post={tid}", "STATE_NO_ACCESS"), (f"pointman://thread/{tid}", "STATE_NO_ACCESS")]
    assert all("object" not in r for r in outside[:2]), outside
    assert "Salary" not in json.dumps(body) and "between us" not in json.dumps(body)
    inside, body = read_as(james)
    assert [(kind(r), r["state"]) for r in inside[:2]] == [("post", "STATE_OPEN"), ("thread", "STATE_OPEN")]
    assert inside[1]["object"] == {"thread": secret["id"]}
    assert "Salary talk" in {x["title"] for x in body["linked"]["threads"]}
    assert "between us" in {x["preview"] for x in body["linked"]["posts"]}
    # a deleted channel's name still matches its old name only while it's there: a ref to it isn't open
    assert all(r["state"] != "STATE_OPEN" for r in inside if kind(r) == "channel")


def test_a_post_that_names_tasks_is_about_each_of_them(env):  # noqa: F811
    """MB-618 (James, thread 1018 [19146]): agents name tasks in their words more often than they pass task_id. A
    post is about its task_id's task and every task its text names, once each: each lists and counts it, and the
    post carries them all. An edit moves them; a DM's post names a task without being listed on it."""
    c, james, scene = env["client"], env["james"], env["scene"]
    project(c, james)
    a, b, d = (task(c, james, t) for t in ("Voice picker", "Sign-in", "Docs"))
    t = start(c, scene, "Work", "start")
    words = f"{b['ref']} needs {a['ref']} first, then {b['ref']} again"
    p = ok(c.post(f"{W}/posts", headers=scene, json={"thread": t["id"], "blocks": [{"text": {"markdown": words}}],
                                                     "task": {"ref": d["ref"]}}), 201)["post"]

    def post() -> dict:
        return read(c, james, p)["post"]

    def listed(x) -> list[str]:
        about = ok(c.get(f"{W}/posts", params={"task": x["ref"], "elsewhere": "true"}, headers=james))
        return [y["id"]["value"] for y in about.get("posts", [])]

    def count(x) -> int:
        return ok(c.get(f"{W}/tasks/{x['ref']}", headers=james))["task"]["work"].get("postCount", 0)

    got = post()
    assert got["links"] == [{"task": x["id"]} for x in (d, b, a)], got["links"]
    assert got["item"] == {"task": d["id"]}                     # the one it carries
    assert all(listed(x) == [p["id"]["value"]] and count(x) == 1 for x in (a, b, d))
    # an edit: what it names now, and only that
    edit(c, scene, p, f"only {a['ref']} and {d['ref']} now")
    assert post()["links"] == [{"task": x["id"]} for x in (d, a)]
    assert (listed(b), count(b), count(a), count(d)) == ([], 0, 1, 1)
    # a DM's post names it, but the task's card is the workspace's: not listed, not counted
    dm = ok(c.post(f"{W}/dms:open", json={"members": [{"handle": "@scene"}]}, headers=james))["channel"]["id"]["value"]
    start(c, james, "Aside", f"about {b['ref']}", channel=dm)
    assert (listed(b), count(b)) == ([], 0)
