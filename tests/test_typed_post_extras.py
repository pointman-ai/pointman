"""What post_message takes beyond words, as CreatePost and CreateThread take it (TYPES-7, docs/dev/types.md): a decision
(an Ask block with a choice), the people a post needs, and when its agent will report and whom it's waiting on. Each is
kept as post_message keeps it, by the same functions (decisions.check and attach, thread_status.promise), and refused
as post_message refuses it, through the typed routes at /v1."""

from messageboard.server import db
from tests.test_board import call, env  # noqa: F401  (a fixture)
from tests.test_typed_conversations import NEXT, general, new_thread, ok
from tests.test_typed_inbox import member


def words(markdown: str) -> dict:
    return {"text": {"markdown": markdown}}


def choice(*options, pick=None) -> dict:
    return {"ask": {"choice": {"options": list(options), **({"pick": pick} if pick else {})}}}


def create(c, who, thr, *blocks, status=201, **more):
    r = c.post(f"{NEXT}/posts", headers=who, json={"thread": {"value": thr}, "blocks": list(blocks), **more})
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


def today(c, who, thr, text, **args) -> str:
    """post_message's post, for what it keeps."""
    said, err = call(c, who, "post_message", thread_id=int(thr.split("_")[1]), text=text, **args)
    assert not err, said
    return "post_" + said.split("[")[1].split("]")[0]


def posts(c, who, thr) -> list[str]:
    return [p["id"]["value"] for p in ok(c.get(f"{NEXT}/posts", headers=who, params={"thread": thr}))["posts"]]


def test_a_decision_is_an_ask_block_with_a_choice(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    thr = new_thread(c, james, "Decide", "Which model?")["id"]["value"]
    post = create(c, scene, thr, words("@james Which model?"), choice("SDXL", " FLUX ", pick=2))
    pid = post["id"]["value"]
    said, ask = post["blocks"]
    assert ask["id"]["value"].startswith("block_") and ask["id"] != said["id"]
    assert ask["ask"] == {"state": "STATE_OPEN", "asker": {"value": member(env, "scene")},
                          "decides": [{"value": member(env, "james")}], "choice": {"options": ["SDXL", "FLUX"], "pick": 2}}
    # the decision post_message makes, for whom the post @mentions, in Needs you
    other = new_thread(c, james, "Decide too", "Which?")["id"]["value"]
    kept = meta(env, today(c, scene, other, "@james Which model?", options=["SDXL", "FLUX"], pick=2))[0]["decision"]
    assert meta(env, pid)[0]["decision"] == kept
    assert ("KIND_DECISION", pid) in [(i["kind"], i["post"]["id"]["value"])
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
    moved = ok(c.post(f"{NEXT}/posts/{pid}/blocks/{ask['id']['value']}:move", headers=scene, json={}))["post"]
    assert [b["id"] for b in moved["blocks"]] == [ask["id"], said["id"]]
    # answered, the block says so: it's the decision as it is now
    ok(c.post(f"{NEXT}/decisions/{pid}:answer", headers=james, json={"choice": 2}))
    answered = ok(c.get(f"{NEXT}/posts/{pid}", headers=james))["post"]["blocks"][0]["ask"]
    assert answered["state"] == "STATE_ANSWERED" and answered["answer"]["choice"] == 2
    assert answered["answer"]["by"] == {"value": member(env, "james")}

    # a thread's first post asks one too
    made = ok(c.post(f"{NEXT}/threads", headers=scene, json={
        "channel": {"value": general(c, james)}, "title": "Tonight?",
        "blocks": [words("@james Ship it tonight?"), choice("Yes", "No", pick=1)]}), 201)["thread"]
    first = "post_" + made["id"]["value"].split("_")[1]
    assert meta(env, first)[0]["decision"]["options"] == ["Yes", "No"]
    assert ok(c.get(f"{NEXT}/posts/{first}", headers=james))["post"]["blocks"][1]["ask"]["state"] == "STATE_OPEN"


def test_what_a_decision_refuses(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    thr = new_thread(c, james, "Decide", "Which model?")["id"]["value"]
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
    thr = new_thread(c, james, "Login", "Can you deploy?")["id"]["value"]
    post = create(c, scene, thr, words("Run `pointman login` on the Mac, please."), needs=[{"handle": "james"}],
                  expect="2700s", waiting_on=[{"handle": "@editor"}])
    pid = post["id"]["value"]
    # kept as post_message keeps them
    other = new_thread(c, james, "Login too", "And you?")["id"]["value"]
    kept, at = meta(env, today(c, scene, other, "Run `pointman login` on the Mac, please.", needs=["james"],
                               expect="45m", waiting_on=["@editor"]))
    mine, mine_at = meta(env, pid)
    assert [mine[k] for k in ("needs", "expect", "waiting_on")] == [kept[k] for k in ("needs", "expect", "waiting_on")]
    assert mine["expect"] == "45m" and mine["expect_by"] - mine_at == kept["expect_by"] - at == 2700
    # in James's Needs you as a request; the thread's status says whom it waits on
    assert ("KIND_REQUEST", pid) in [(i["kind"], i["post"]["id"]["value"])
                                     for i in ok(c.get(f"{NEXT}/needsYou", headers=james))["items"]]
    [line] = ok(c.get(f"{NEXT}/threads/{thr}", headers=james))["status"]
    assert (line["member"], line["state"], line["waitingOn"]) == (
        {"value": member(env, "scene")}, "STATE_WAITING", [{"value": member(env, "editor")}])
    # people by id too, and an hour and a half as post_message says it
    by_id = create(c, scene, thr, words("And sign the build."), needs=[{"id": {"value": member(env, "james")}}],
                   expect="5400s", waiting_on=[{"id": {"value": member(env, "editor")}}])
    assert meta(env, by_id["id"]["value"])[0]["expect"] == "1h30m"
    # a thread's first post takes them too
    made = ok(c.post(f"{NEXT}/threads", headers=scene, json={
        "channel": {"value": general(c, james)}, "title": "Keys", "blocks": [words("I need the AWS keys.")],
        "needs": [{"handle": "james"}], "expect": "3600s"}), 201)["thread"]
    first = meta(env, "post_" + made["id"]["value"].split("_")[1])[0]
    assert first["needs"] == mine["needs"] and first["expect"] == "1h"


def test_what_needs_and_promises_refuse(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    thr = new_thread(c, james, "Login", "Can you deploy?")["id"]["value"]
    before = posts(c, james, thr)
    say = words("Waiting on you.")
    for more, why in (({"needs": [{"handle": "editor"}]}, "needs is people"),
                      ({"needs": [{"handle": "nobody"}]}, "@nobody isn't one here"),
                      ({"needs": [{"id": {"value": "mem_999999"}}]}, "mem_999999 isn't anyone here"),
                      ({"expect": "30s"}, "expect"),
                      ({"expect": "86401s"}, "expect"),
                      ({"waiting_on": [{"handle": "scene"}]}, "waiting_on is others"),
                      ({"waiting_on": [{"handle": "nobody"}]}, "@nobody isn't one")):
        r = create(c, scene, thr, say, status=422, **more)
        assert why in r.text, (more, r.text)
    assert posts(c, james, thr) == before


def test_the_tools(env):  # noqa: F811
    """create_post at /next/mcp with a decision among its blocks, needs, expect and waiting_on, as post_message takes
    them (handles for people, a duration as text)."""
    from tests.test_typed_mcp import call, line

    c, james, scene = env["client"], env["james"], env["scene"]
    thr = new_thread(c, james, "Decide", "Which model?")["id"]["value"]
    text, err = call(c, scene, "create_post", thread=thr, blocks=["@james Which model?", choice("SDXL", "FLUX", pick=2)],
                     needs=["james"], expect="2700s", waiting_on=["editor"])
    assert not err, text
    kept = meta(env, line(text, "id"))[0]
    assert kept["decision"]["options"] == ["SDXL", "FLUX"] and kept["expect"] == "45m"
    assert kept["needs"] == [int(member(env, "james").split("_")[1])]
    text, err = call(c, scene, "create_post", thread=thr, blocks=["Which?", choice("Only")])
    assert err and "2 to 4 options" in text, text
