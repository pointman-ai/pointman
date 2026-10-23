"""Events through the typed routes (TYPES-6, docs/dev/types.md): ListEvents under /next from events_service.proto, each
kind of event its own payload in Event's oneof, holding what changed as step 2's resources, with the summaries of what
they link. Each test makes the real change and reads its event back."""

from tests.test_board import call, channel_id, env  # noqa: F401  (env is a fixture)

NEXT = "/next/v1/workspaces/ws_1"


def ok(r, status=200) -> dict:
    assert r.status_code == status, r.text
    return r.json()


def cursor(c, who) -> dict:
    """Where to follow on from: no events, just the cursor."""
    body = ok(c.get(f"{NEXT}/events", headers=who))
    assert body.get("events", []) == [] and not body.get("gap")
    return body["next"]


def since(c, who, after: dict, **params) -> dict:
    return ok(c.get(f"{NEXT}/events", params={"after": after["value"], **params}, headers=who))


def of(body: dict, kind: str) -> list[dict]:
    """The events of one kind (its payload's JSON name: postCreated), each whole."""
    return [e for e in body.get("events", []) if kind in e]


def general(c, who) -> str:
    return f"ch_{channel_id(c, who, 'general')}"


def new_thread(c, who, title, words, channel=None) -> dict:
    return ok(c.post(f"{NEXT}/threads", headers=who, json={
        "channel": {"value": channel or general(c, who)}, "title": title,
        "blocks": [{"text": {"markdown": words}}]}), 201)["thread"]


def new_post(c, who, thr: str, words: str, **more) -> dict:
    return ok(c.post(f"{NEXT}/posts", headers=who, json={
        "thread": {"value": thr}, "blocks": [{"text": {"markdown": words}}], **more}), 201)["post"]


def linked_ids(body, kind) -> set[str]:
    return {s["id"]["value"] for s in body.get("linked", {}).get(kind, [])}


def test_posts_and_threads(env):  # noqa: F811
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    start = cursor(c, james)
    assert start["value"].startswith("evt_")
    thr = new_thread(c, scene, "Loft", "@james too blue?")
    root = thr["id"]["value"].replace("thr", "post")
    reply = new_post(c, scene, thr["id"]["value"], "warmer")
    rid = reply["id"]["value"]
    ok(c.post(f"{NEXT}/posts/{rid}/reactions", headers=james, json={"emoji": "👍"}), 201)
    ok(c.patch(f"{NEXT}/posts/{rid}", headers=scene, json={"blocks": [{"text": {"markdown": "warmer, please"}}]}))
    page = since(c, james, start)
    made = of(page, "threadCreated")[0]
    assert made["threadCreated"]["post"]["id"]["value"] == root and made["thread"] == thr["id"]
    assert made["channel"]["value"] == general(c, james) and made["workspace"] == {"value": "ws_1"}
    assert made["id"]["value"].startswith("evt_") and made["time"].endswith("Z")
    assert made["threadCreated"]["post"]["blocks"][0]["text"]["markdown"] == "@james too blue?"
    # your badges after it: scene asked james, so it's in his inbox and waits on him
    assert made["threadCreated"]["counts"] == {"unread": 1, "mentions": 1, "inbox": 1, "needsYou": 1}
    posted = of(page, "postCreated")[0]["postCreated"]
    assert posted["post"]["id"]["value"] == rid and posted["activity"]["post"]["value"] == rid
    reacted = of(page, "reactionChanged")[0]["reactionChanged"]
    assert reacted["activity"]["reactions"][0]["emoji"] == "👍" and "counts" not in reacted
    edited = of(page, "postEdited")[0]["postEdited"]
    assert edited["post"]["blocks"][0]["text"]["markdown"] == "warmer, please"
    # who wrote and where: their summaries once, beside the events (the posts themselves are whole)
    assert {m["handle"] for m in page["linked"]["members"]} >= {"scene", "james"}
    assert thr["id"]["value"] in linked_ids(page, "threads") and root not in linked_ids(page, "posts")
    # gone: its id, and the badges after it
    ok(c.delete(f"{NEXT}/posts/{rid}", headers=james))
    later = since(c, james, page["next"])
    gone = of(later, "postDeleted")[0]
    assert gone["postDeleted"]["post"]["value"] == rid and gone["thread"] == thr["id"] and "counts" in gone["postDeleted"]
    # read in another app: the reader's own, with what they've read up to
    ok(c.patch(f"{NEXT}/threads/{thr['id']['value']}/readState", headers=editor, json={}))
    read = of(since(c, editor, later["next"]), "threadRead")
    v1 = [e for e in ok(c.get("/v1/workspaces/ws_1/events", params={"after": later["next"]["value"]}, headers=editor))[
        "items"] if e["type"] == "thread.read"]
    assert read and read[-1]["thread"] == thr["id"] and read[-1]["threadRead"]["readThrough"]["value"] == v1[-1][
        "read_through"]
    assert "counts" in read[-1]["threadRead"] and read[-1]["threadRead"]["counts"].get("unread", 0) == 0   # (0s left out)
    assert not of(since(c, james, later["next"]), "threadRead")
    # caught up: nothing new, and the cursor holds
    again = since(c, james, page["next"])
    assert since(c, james, again["next"]).get("events", []) == [] and since(c, james, again["next"])["next"] == again["next"]
