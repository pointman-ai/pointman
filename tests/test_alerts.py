"""What notifies a person (alerts.py, MB-547; James, thread 649 [16830]): a post that's in their Needs you, @mentions
them or is a DM with them, and a record blocked on them or failed, each marked `alert` for the apps' banners; core's
own pushes only ever to the one person a card or an ask is for, and none for a file shared or a job's end."""

from types import SimpleNamespace

import pytest

from messageboard.server import db, decisions, push
from tests.fake_vault_node import Node
from tests.test_board import call, env  # noqa: F401  (env is a fixture)
from tests.test_needs import bind, cursor, mine, report
from tests.test_server import make_token, publish, upload
from tests.test_typed_conversations import new_channel, new_post
from tests.test_typed_mcp import line
from tests.test_v1 import png

W = "/v1/workspaces/ws_1"


def alerts(c, h) -> dict[str, tuple[str, bool]]:
    """Each inbox post's id (ListInbox's): (why it's there, whether it notifies)."""
    r = c.get(f"{W}/inbox", headers=h)
    assert r.status_code == 200, r.text
    return {i["post"]["id"]: (i["why"], i.get("alert", False)) for i in r.json().get("items", [])}


def sent_to(env, monkeypatch) -> list[dict]:
    """The pushes core sends, kept here: none reach Apple."""
    sent = []
    monkeypatch.setattr(env["app"].state.ctx.notifier, "send_async", lambda **kw: sent.append(kw))
    return sent


def test_a_post_notifies_you_only_when_its_for_you(env):  # noqa: F811
    """James: "just those that mention us, flag for attention etc - ie the notifications that end up in needs you".
    A mention, a DM, a post that needs you and a decision put to you notify; a reply to your post and a reply in a
    thread you follow wait in the inbox without a banner, unless they mention you."""
    c, james, scene = env["client"], env["james"], env["scene"]
    ch = new_channel(c, james, "Loft", "Too blue?")
    cid, top = ch["id"], ch["lastPost"]["id"]
    reply = new_post(c, scene, cid, "on it", reply_to={"id": top})
    q = new_post(c, james, cid, "warmer?")
    in_thread = new_post(c, scene, q["id"], "yes, 3200K", reply_to={"id": q["id"]})
    more = new_post(c, scene, q["id"], "and the rim light")          # in a thread he follows: he started it
    mention = new_post(c, scene, cid, "@james can you check the cut?")
    called = new_post(c, scene, cid, "@james done, see above", reply_to={"id": top})   # a reply that mentions him
    dm = c.post(f"{W}/dms:open", json={"members": [{"name": "james"}]}, headers=scene).json()["channel"]
    dm_post = new_post(c, scene, dm["id"], "a word")
    text, err = call(c, scene, "create_post", channel=cid, blocks=["please approve the deploy"], needs=["james"])
    assert not err, text
    needed = line(text, "id")
    text, err = call(c, scene, "create_post", channel=cid,
                     blocks=["@james which model?", {"ask": {"choice": {"options": ["SDXL", "FLUX"], "pick": 2}}}])
    assert not err, text
    decision = line(text, "id")

    assert alerts(c, james) == {
        reply["id"]: ("WHY_REPLY", False), in_thread["id"]: ("WHY_REPLY", False),
        more["id"]: ("WHY_FOLLOW", False), mention["id"]: ("WHY_MENTION", True),
        called["id"]: ("WHY_MENTION", True), dm_post["id"]: ("WHY_DM", True),
        needed: ("WHY_NEEDS", True), decision: ("WHY_NEEDS", True)}
    # his own posts never notify him, and a plain post in his channel isn't in his inbox at all
    plain = new_post(c, scene, cid, "a plain post in james's channel")
    assert plain["id"] not in alerts(c, james) and q["id"] not in alerts(c, james)


def test_everything_in_needs_you_notifies(env):  # noqa: F811
    """The two never disagree: each post in a person's Needs you (a decision) or asked of them (a request, an
    agent's question: Asked of you's since MB-849) is in their inbox marked `alert`."""
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    cid = new_channel(c, james, "Loft", "Too blue?")["id"]
    asked = new_post(c, scene, cid, "@james which model?")
    question = new_post(c, editor, cid, "@james should I render the loft tonight?")
    request = new_post(c, editor, cid, "@james please sign in to Figma on the studio Mac")
    text, err = call(c, scene, "create_post", channel=cid, blocks=["the key for the render farm"], needs=["james"])
    assert not err, text
    conn = db.connect(env["data"] / "board.db")
    try:
        decisions.attach(conn, int(asked["id"].split("_")[1]), ["SDXL", "FLUX"], 2)
    finally:
        conn.close()
    needs = [x["post"]["id"] for x in c.get(f"{W}/needsYou", headers=james).json().get("items", [])]
    asks = [x["post"]["id"] for x in c.get(f"{W}/asked", headers=james).json().get("items", [])]
    assert needs == [asked["id"]] and {question["id"], request["id"]} <= set(asks) and len(asks) == 3
    needs += asks
    got = alerts(c, james)
    assert all(got[p][1] for p in needs), {p: got.get(p) for p in needs}


def test_a_record_notifies_while_its_blocked_on_you_or_failed(env):  # noqa: F811
    """A sign-in, a permission or a question an agent's session is blocked on notifies (James: "needs you can also
    include things like requests for auth etc, so still allow those through"), and so does a failure; a done one
    waits in Needs you without a banner, as a job's end does."""
    bind(env)
    since = cursor(env)
    base = {"app": "claude-code", "for": ["james"]}
    assert report(env, {**base, "id": "studio/sessions/scene/auth", "state": "blocked", "kind": "auth",
                        "title": "Sign in to Claude"},
                  {**base, "id": "studio/sessions/scene/permission", "state": "blocked", "kind": "permission"},
                  {**base, "id": "studio/sessions/editor/error", "state": "error", "title": "it failed"},
                  {**base, "id": "studio/checks/render", "state": "done", "title": "cargo build"},
                  {**base, "id": "studio/checks/shell", "state": "working"}).status_code == 200
    assert {r["id"]: r.get("alert", False) for r in mine(env)} == {
        "studio/sessions/scene/auth": True, "studio/sessions/scene/permission": True,
        "studio/sessions/editor/error": True, "studio/checks/render": False}
    # the event carries the same
    r = env["client"].get(f"{W}/events", params={"after": since, "limit": 500}, headers=env["james"])
    assert r.status_code == 200, r.text
    [last] = [e["needsYouChanged"] for e in r.json().get("events", []) if "needsYouChanged" in e][-1:]
    records = {x["id"]: x.get("alert", False) for x in last.get("records", [])}
    assert records["studio/checks/render"] is False and records["studio/sessions/scene/auth"] is True


def test_a_file_shared_and_a_job_ending_push_nobody(env, monkeypatch):  # noqa: F811
    """These went to every registered device, anyone's: "Loft: cut" for each file published, "Mac: done" for each
    job. Now nothing: where they're for someone, it's a post in that person's inbox."""
    c, james, mac = env["client"], env["james"], env["mac"]
    sent = sent_to(env, monkeypatch)
    sha = upload(c, mac, png(), mime="image/png")
    publish(c, mac, "loft/cut.png", [{"role": "image", "sha256": sha, "name": "cut.png", "mime": "image/png"}])
    job = c.post(f"{W}/jobs", json={"job": {"kind": "resolve.render"}}, headers=james)
    assert job.status_code == 201, job.text
    for status in ("running", "done"):
        r = c.patch(f"/api/requests/{job.json()['job']['id'][4:]}", json={"status": status, "message": "rendered"},
                    headers=mac)
        assert r.status_code == 200, r.text
    failed = c.post(f"{W}/jobs", json={"job": {"kind": "resolve.render"}}, headers=james).json()["job"]
    assert c.patch(f"/api/requests/{failed['id'][4:]}", json={"status": "failed", "message": "no"},
                   headers=mac).status_code == 200
    assert sent == []


def test_a_machines_new_key_pushes_its_owner_only(env, monkeypatch):  # noqa: F811
    """An auth ask: the owner approves a machine's key, so it's their push, not every device's."""
    c = env["client"]
    make_token(env["data"], "ada", "member", "human")
    bind(env)
    sent = sent_to(env, monkeypatch)
    Node(env["app"], env["mac"]).announce()
    conn = db.connect(env["data"] / "board.db")
    try:
        owner = db.owner_member(conn)
    finally:
        conn.close()
    assert [(s["title"], s["member_id"]) for s in sent] == [("Approve studio?", owner)]
    assert c.get(f"{W}/inbox", headers=env["james"]).json()["items"][0]["alert"] is True   # the DM about it notifies


@pytest.mark.both_cores
def test_a_push_is_one_persons_devices(env, monkeypatch):  # noqa: F811
    """send_async needs the person: there's no push to every device any more. Sent, it goes to theirs alone (to a
    stand-in for Apple: nothing leaves the test)."""
    data = env["data"]
    ada = make_token(data, "ada", "member", "human")
    for h, token in ((env["james"], "aaaa1111"), (ada, "bbbb2222")):
        r = env["client"].post("/v1/me/pushTokens", headers=h, json={
            "pushToken": {"token": token, "environment": "ENVIRONMENT_DEVELOPMENT"}})
        assert r.status_code == 201, r.text
    conn = db.connect(data / "board.db")
    try:
        james = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    finally:
        conn.close()
    notifier = push.Notifier()
    with pytest.raises(TypeError):
        notifier.send_async(conn_factory=lambda: db.connect(data / "board.db"), title="t", body="b")

    posted = []

    class Apple:
        def __init__(self, **kw):
            pass

        def __enter__(self):
            return self

        def __exit__(self, *a):
            return False

        def post(self, url, **kw):
            posted.append(url)
            return SimpleNamespace(status_code=200, text="")

    import httpx
    monkeypatch.setattr(httpx, "Client", Apple)
    monkeypatch.setattr(notifier, "_token", lambda: "jwt")
    notifier._send(lambda: db.connect(data / "board.db"), "t", "b", {}, james)
    assert posted == ["https://api.sandbox.push.apple.com/3/device/aaaa1111"]
