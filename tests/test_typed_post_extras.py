"""What a post takes beyond words, as CreatePost and CreateThread take it (TYPES-7, docs/dev/types.md): a decision (an
Ask block with a choice), the people a post needs, and when its agent will report and whom it's waiting on. Each is
kept by the functions core's posts always kept it with (decisions.check and attach, thread_status.promise), in the
stored shape written out here, and refused as they refuse it, through the typed routes at /v1."""

from messageboard.server import db
from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_typed_conversations import NEXT, general, new_thread, ok
from tests.test_typed_inbox import member


def words(markdown: str) -> dict:
    return {"text": {"markdown": markdown}}


def choice(*options, pick=None) -> dict:
    return {"ask": {"choice": {"options": list(options), **({"pick": pick} if pick else {})}}}


def create(c, who, thr, *blocks, status=201, **more):
    r = c.post(f"{NEXT}/posts", headers=who, json={"thread": {"id": thr}, "blocks": list(blocks), **more})
    assert r.status_code == status, r.text
    return r.json()["post"] if status == 201 else r


def meta(env, post: str) -> tuple[dict, float]:
    """A post's meta as core keeps it, and when it was posted."""
    conn = db.connect(env["data"] / "board.db")
    try:
        row = conn.execute("SELECT meta, created_at FROM messages WHERE id = ?", (int(post.split("_")[1]),)).fetchone()
        return db.loads(row["meta"], {}) or {}, row["created_at"]
    finally:
        conn.close()


def number(member_id: str) -> int:
    """A member as core's meta keeps it: its number."""
    return int(member_id.split("_")[1])


def posts(c, who, thr) -> list[str]:
    return [p["id"] for p in ok(c.get(f"{NEXT}/posts", headers=who, params={"thread": thr}))["posts"]]


def test_a_decision_is_an_ask_block_with_a_choice(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    thr = new_thread(c, james, "Decide", "Which model?")["id"]
    post = create(c, scene, thr, words("@james Which model?"), choice("SDXL", " FLUX ", pick=2))
    pid = post["id"]
    said, ask = post["blocks"]
    assert ask["id"].startswith("block_") and ask["id"] != said["id"]
    assert ask["ask"] == {"state": "STATE_OPEN", "asker": {"id": member(env, "scene"), "name": "scene"},
                          "decides": [{"id": member(env, "james"), "name": "james"}], "choice": {"options": ["SDXL", "FLUX"], "pick": 2}}
    # the decision as core keeps it, for whom the post @mentions, in Needs you
    assert meta(env, pid)[0]["decision"] == {"options": ["SDXL", "FLUX"], "pick": 2, "for": [number(member(env, "james"))],
                                             "asker": "scene", "status": "open"}
    assert ("KIND_DECISION", pid) in [(i["kind"], i["post"]["id"])
                                      for i in ok(c.get(f"{NEXT}/needsYou", headers=james))["items"]]
    assert ok(c.get(f"{NEXT}/posts/{pid}", headers=james))["post"]["blocks"][1]["ask"]["choice"]["options"] == [
        "SDXL", "FLUX"]

    # changed, it stays as asked: sent back as read, it's kept; changed or gone, refused (it's drawn from its record,
    # as typesmovein's drawn blocks are: it changes through DecisionService)
    got = ok(c.patch(f"{NEXT}/posts/{pid}", headers=scene, json={
        "blocks": [{"id": said["id"], **words("@james Which model, SDXL or FLUX?")}, ask]}))["post"]
    assert got["blocks"][1] == ask and got["blocks"][0]["text"]["markdown"].endswith("SDXL or FLUX?")
    for blocks in ([said, {"id": ask["id"], **choice("SDXL", "FLUX", "Both")}], [said]):
        r = c.patch(f"{NEXT}/posts/{pid}", headers=scene, json={"blocks": blocks})
        assert r.status_code == 422 and "DecisionService" in r.text, r.text
    r = c.post(f"{NEXT}/posts/{pid}/blocks", headers=scene, json={"block": choice("A", "B")})
    assert r.status_code == 422 and "decision is asked when it's posted" in r.text, r.text
    moved = ok(c.post(f"{NEXT}/posts/{pid}/blocks/{ask['id']}:move", headers=scene, json={}))["post"]
    assert [b["id"] for b in moved["blocks"]] == [ask["id"], said["id"]]
    # answered, the block says so: it's the decision as it is now
    ok(c.post(f"{NEXT}/decisions/{pid}:answer", headers=james, json={"choice": 2}))
    answered = ok(c.get(f"{NEXT}/posts/{pid}", headers=james))["post"]["blocks"][0]["ask"]
    assert answered["state"] == "STATE_ANSWERED" and answered["answer"]["choice"] == 2
    assert answered["answer"]["by"] == {"id": member(env, "james"), "name": "james"}

    # a thread's first post asks one too
    made = ok(c.post(f"{NEXT}/threads", headers=scene, json={
        "channel": {"id": general(c, james)}, "title": "Tonight?",
        "blocks": [words("@james Ship it tonight?"), choice("Yes", "No", pick=1)]}), 201)["thread"]
    first = "post_" + made["id"].split("_")[1]
    assert meta(env, first)[0]["decision"]["options"] == ["Yes", "No"]
    assert ok(c.get(f"{NEXT}/posts/{first}", headers=james))["post"]["blocks"][1]["ask"]["state"] == "STATE_OPEN"


def test_what_a_decision_refuses(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    thr = new_thread(c, james, "Decide", "Which model?")["id"]
    before = posts(c, james, thr)
    say = words("@james Which?")
    for blocks, why in (
            ([say, choice("Only")], "2 to 4 options"),
            ([say, choice("A", "B", "C", "D", "E")], "2 to 4 options"),
            ([say, choice("Same", "same")], "must differ"),
            ([say, choice("A", "x" * 81)], "short label"),
            ([say, choice("A", "B", pick=3)], "pick"),
            ([say, choice("A", "B"), choice("C", "D")], "blocks[2]: a post asks one decision"),
            ([say, {"layout": {"stack": {"children": [say, choice("A", "B")]}}}, choice("C", "D")], "one decision"),
            ([say, {"ask": {"permission": {"rule": "Bash(ls)"}}}], "a decision is an Ask with a choice"),
            ([choice("A", "B")], "needs words too")):
        r = create(c, scene, thr, *blocks, status=422)
        assert why in r.text, (blocks, r.text)
    assert posts(c, james, thr) == before


def test_needs_expect_and_waiting_on(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    thr = new_thread(c, james, "Login", "Can you deploy?")["id"]
    post = create(c, scene, thr, words("Run `pointman login` on the Mac, please."), needs=[{"name": "james"}],
                  expect="2700s", waiting_on=[{"name": "editor"}])
    pid = post["id"]
    # kept as core keeps them: people and whom it waits on by number, the promise in words and as a time
    mine, mine_at = meta(env, pid)
    assert {k: mine[k] for k in ("needs", "expect", "waiting_on")} == {
        "needs": [number(member(env, "james"))], "expect": "45m", "waiting_on": [number(member(env, "editor"))]}
    assert mine["expect_by"] - mine_at == 2700
    # asked of James as a request, in his Inbox and not his Needs you (MB-849); the thread's status says whom it
    # waits on
    assert ("KIND_REQUEST", pid) in [(i["kind"], i["post"]["id"])
                                     for i in ok(c.get(f"{NEXT}/asked", headers=james))["items"]]
    assert pid not in [i["post"]["id"] for i in ok(c.get(f"{NEXT}/needsYou", headers=james)).get("items", [])]
    [line] = ok(c.get(f"{NEXT}/threads/{thr}", headers=james))["status"]
    assert (line["member"], line["state"], line["waitingOn"]) == (
        {"id": member(env, "scene"), "name": "scene"}, "STATE_WAITING", [{"id": member(env, "editor"), "name": "editor"}])
    # people by id too, and an hour and a half in the words core keeps
    by_id = create(c, scene, thr, words("And sign the build."), needs=[{"id": member(env, "james")}],
                   expect="5400s", waiting_on=[{"id": member(env, "editor")}])
    assert meta(env, by_id["id"])[0]["expect"] == "1h30m"
    # a thread's first post takes them too
    made = ok(c.post(f"{NEXT}/threads", headers=scene, json={
        "channel": {"id": general(c, james)}, "title": "Keys", "blocks": [words("I need the AWS keys.")],
        "needs": [{"name": "james"}], "expect": "3600s"}), 201)["thread"]
    first = meta(env, "post_" + made["id"].split("_")[1])[0]
    assert first["needs"] == mine["needs"] and first["expect"] == "1h"


def test_what_needs_and_promises_refuse(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    thr = new_thread(c, james, "Login", "Can you deploy?")["id"]
    before = posts(c, james, thr)
    say = words("Waiting on you.")
    for more, status, why in (({"needs": [{"name": "editor"}]}, 422, "needs is people"),
                              ({"needs": [{"name": "nobody"}]}, 404, "needs[0]: no member nobody"),
                              ({"needs": [{"id": "mem_999999"}]}, 422, "mem_999999 isn't anyone here"),
                              ({"expect": "30s"}, 422, "expect"),
                              ({"expect": "86401s"}, 422, "expect"),
                              ({"waiting_on": [{"name": "scene"}]}, 422, "waiting_on is others"),
                              ({"waiting_on": [{"name": "nobody"}]}, 404, "waiting_on[0]: no member nobody")):
        r = create(c, scene, thr, say, status=status, **more)
        assert why in r.text, (more, r.text)
    assert posts(c, james, thr) == before


def test_the_tools(env):  # noqa: F811
    """create_post at /mcp with a decision among its blocks, needs, expect and waiting_on (handles for people, a
    duration as text)."""
    from tests.test_typed_mcp import call, line

    c, james, scene = env["client"], env["james"], env["scene"]
    thr = new_thread(c, james, "Decide", "Which model?")["id"]
    text, err = call(c, scene, "create_post", thread=thr, blocks=["@james Which model?", choice("SDXL", "FLUX", pick=2)],
                     needs=["james"], expect="2700s", waiting_on=["editor"])
    assert not err, text
    kept = meta(env, line(text, "id"))[0]
    assert kept["decision"]["options"] == ["SDXL", "FLUX"] and kept["expect"] == "45m"
    assert kept["needs"] == [int(member(env, "james").split("_")[1])]
    text, err = call(c, scene, "create_post", thread=thr, blocks=["Which?", choice("Only")])
    assert err and "2 to 4 options" in text, text
