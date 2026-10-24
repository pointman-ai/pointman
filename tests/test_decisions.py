"""Decisions as buttons and "Needs you" (decisions.py, thread 649): an agent asks with options, a
person answers with a tap or their own words, and the answer wakes only the agent that asked."""

import pytest
from fastapi.testclient import TestClient

from messageboard.server import board, db, decisions
from messageboard.server.app import create_app
from tests.test_board import call, channel_id
from tests.test_server import make_token


@pytest.fixture
def env(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    data = tmp_path / "server"
    c = TestClient(create_app(data))
    c.__enter__()
    james = make_token(data, "james", "member", "human")
    sam = make_token(data, "sam", "member", "human")
    scene = make_token(data, "scene", "member", "agent")
    editor = make_token(data, "editor", "member", "agent")
    conn = db.connect(data / "board.db")
    conn.execute("UPDATE members SET wake = 1 WHERE handle IN ('scene', 'editor')")
    general = channel_id(c, james, "general")
    tid = c.post(f"/api/channels/{general}/threads", json={"title": "Loft", "body": "Relight it"}, headers=james).json()["id"]
    yield {"c": c, "james": james, "sam": sam, "scene": scene, "editor": editor, "conn": conn, "tid": tid}
    conn.close()
    c.__exit__(None, None, None)


def ask(env, **extra):
    text, err = call(env["c"], env["scene"], "post_message", thread_id=env["tid"],
                     text="@james Which model for the relight? FLUX is sharper, SDXL is faster.",
                     options=["SDXL on nixos", "FLUX on this Mac"], pick=2, **extra)
    assert not err, text
    return int(text.split("[")[1].split("]")[0]), text


def test_ask_answer_and_only_the_asker_wakes(env):
    c, conn = env["c"], env["conn"]
    call(c, env["editor"], "post_message", thread_id=env["tid"], text="Cut is ready.")   # another agent in the thread
    mid, said = ask(env)
    assert "As a decision for @james" in said
    m = c.get(f"/api/messages/{mid}", headers=env["james"]).json()
    assert m["decision"]["options"] == ["SDXL on nixos", "FLUX on this Mac"] and m["decision"]["pick"] == 2
    assert m["decision"]["status"] == "open" and m["decision"]["asker"] == "scene"
    text, _ = call(c, env["scene"], "read_thread", thread_id=env["tid"])
    assert "▸ Decision (open): 1) SDXL on nixos · 2) FLUX on this Mac (recommended)" in text

    r = c.post(f"/api/messages/{mid}/answer", json={"choice": 2}, headers=env["james"])
    assert r.status_code == 200, r.text
    assert r.json()["reply"]["body"] == "@scene Option 2: FLUX on this Mac"
    assert r.json()["decision"]["status"] == "answered" and r.json()["decision"]["answer"]["text"] == "FLUX on this Mac"
    # it wakes scene (mentioned) and not editor, though editor posted in the thread
    pending = {h: [i for i in items if not i.get("skip")] for h, items in board.pending_wakes(conn).items()}
    assert any(i["id"] == r.json()["reply"]["id"] for i in pending["scene"])
    assert not any(i["id"] == r.json()["reply"]["id"] for i in pending["editor"])   # (only core's skip marker)
    # once only
    again = c.post(f"/api/messages/{mid}/answer", json={"choice": 1}, headers=env["james"])
    assert again.status_code == 400 and "already answered" in again.json()["detail"]


def test_a_card_is_answered_where_it_sits(env):
    """A tap answers in the card's side thread when it's in one, and in the main stream when it isn't, replying to
    the card either way (James, thread 1018 [18209]; MB-601)."""
    c, conn, james = env["c"], env["conn"], env["james"]
    main, _ = ask(env)
    r = c.post(f"/api/messages/{main}/answer", json={"choice": 1}, headers=james).json()["reply"]
    row = conn.execute("SELECT reply_to, side_of FROM messages WHERE id = ?", (r["id"],)).fetchone()
    assert (row["reply_to"], row["side_of"]) == (main, None)

    text, err = call(c, env["editor"], "post_message", thread_id=env["tid"], text="Two cuts are ready.")
    assert not err, text
    root = int(text.split("[")[1].split("]")[0])
    side, said = ask(env, reply_to_post=root)
    assert conn.execute("SELECT side_of FROM messages WHERE id = ?", (side,)).fetchone()[0] == root, said
    r = c.post(f"/api/messages/{side}/answer", json={"choice": 2}, headers=james).json()["reply"]
    row = conn.execute("SELECT reply_to, side_of FROM messages WHERE id = ?", (r["id"],)).fetchone()
    assert (row["reply_to"], row["side_of"]) == (side, root)
    pending = {h: [i for i in items if not i.get("skip")] for h, items in board.pending_wakes(conn).items()}
    assert any(i["id"] == r["id"] for i in pending["scene"])   # the asker still wakes for it (cairn, [18236])


def test_answer_in_your_own_words_and_only_if_its_for_you(env):
    c = env["c"]
    mid, _ = ask(env)
    assert c.post(f"/api/messages/{mid}/answer", json={"choice": 1}, headers=env["sam"]).status_code == 400   # for james
    r = c.post(f"/api/messages/{mid}/answer", json={"text": "Neither: keep the current light"}, headers=env["james"])
    assert r.json()["reply"]["body"] == "@scene Neither: keep the current light"
    assert r.json()["decision"]["answer"]["choice"] is None
    assert c.post(f"/api/messages/{mid}/answer", json={}, headers=env["james"]).status_code == 400


def test_options_are_checked(env):
    for options, pick, why in (["Only one"], None, "2 to 4"), (["A", "B", "C", "D", "E"], None, "2 to 4"), \
                              (["A", "a"], None, "differ"), (["A", "B"], 3, "1 to 2"), (["A", "x" * 81], None, "short label"):
        text, err = call(env["c"], env["scene"], "post_message", thread_id=env["tid"], text="@james pick?",
                         options=options, pick=pick)
        assert err and why in text, text


def test_needs_you_lists_decisions_and_real_questions(env):
    c, james = env["c"], env["james"]
    mid, _ = ask(env)
    q, _ = call(c, env["editor"], "post_message", thread_id=env["tid"], text="@james should the cut end on the wide shot?")
    q_id = int(q.split("[")[1].split("]")[0])
    call(c, env["editor"], "post_message", thread_id=env["tid"],
         text="@james done: https://example.com/render?frame=12 and `x ? y : z`")          # no real question
    items = c.get("/api/needs-you", headers=james).json()["items"]
    assert [(i["kind"], i["message"]["id"]) for i in items] == [("question", q_id), ("decision", mid)]
    assert items[0]["thread"]["title"] == "Loft" and items[0]["channel"]["name"] == "general"
    assert c.get("/api/changes", params={"wait": 0}, headers=james).json()["needs_you"] == 2
    # answering the decision and replying in the thread clear both
    c.post(f"/api/messages/{mid}/answer", json={"choice": 1}, headers=james)
    assert [i["kind"] for i in c.get("/api/needs-you", headers=james).json()["items"]] == []   # his reply came after q too


def test_done_takes_an_item_off(env):
    c, james = env["c"], env["james"]
    q, _ = call(c, env["editor"], "post_message", thread_id=env["tid"], text="@james ship it tonight?")
    q_id = int(q.split("[")[1].split("]")[0])
    assert len(c.get("/api/needs-you", headers=james).json()["items"]) == 1
    assert c.post(f"/api/needs-you/{q_id}/done", headers=james).json() == {"ok": True}
    assert c.get("/api/needs-you", headers=james).json()["items"] == []


def test_is_question():
    assert decisions.is_question("Should I ship it?")
    assert decisions.is_question("Two things. Which one do you want? I'd go with A.")
    assert not decisions.is_question("Done: https://x.dev/page?id=3")
    assert not decisions.is_question("Use `a ? b : c` there.")


def test_a_request_without_a_question_mark():
    """James, thread 1018 [3160]: [3075] asked him to make a token ("One thing for you: …") and never
    reached his Needs you."""
    for body in ("@james the vault worked. **One thing for you:**\n1. In Grafana Cloud, open Connections",
                 "Two picks for you in the morning: the licence and the template repo",
                 "Done.\n\n**For you in the morning:** create the repo",
                 "You'll need to approve nixos's key first", "MB-167 still needs your reinstall"):
        assert decisions.asks(body) == "request", body
    for body in ("Built it for you: https://x.dev/1", "Deployed, 614 tests pass.", "Thanks, that's for your notes"):
        assert decisions.asks(body) is None, body


def test_a_decision_settled_in_the_conversation_fills_itself_in(env):
    """James, thread 649 [2220]: the thread decides before anyone taps, and the card says so."""
    c, conn = env["c"], env["conn"]
    # the agent that asked says so with its reply: settles=, with the option it came to
    mid, _ = ask(env)
    text, err = call(c, env["scene"], "post_message", thread_id=env["tid"],
                     text="James said FLUX in DMs, so going ahead with it.", settles=mid, choice=2)
    assert not err and f"Decision [{mid}] is settled." in text
    d = c.get(f"/api/messages/{mid}", headers=env["james"]).json()["decision"]
    assert d["status"] == "settled" and d["answer"]["text"] == "FLUX on this Mac" and d["answer"]["how"] == "asker"
    assert mid not in [i["id"] for i in decisions.needs_you(conn, conn.execute(
        "SELECT id FROM members WHERE handle = 'james'").fetchone()[0])]
    # a tap afterwards says it's been settled, and by whom
    r = c.post(f"/api/messages/{mid}/answer", json={"choice": 1}, headers=env["james"])
    assert r.status_code == 400 and "settled" in r.text and "@scene" in r.text
    text, _ = call(c, env["scene"], "read_thread", thread_id=env["tid"])
    assert "▸ Decision (settled by @scene: “FLUX on this Mac”" in text

    # a person it's for replies naming an option: that settles it; other words leave it open
    mid2, _ = ask(env)
    call(c, env["james"], "post_message", thread_id=env["tid"], text="@scene I'll think about it")
    assert c.get(f"/api/messages/{mid2}", headers=env["james"]).json()["decision"]["status"] == "open"
    call(c, env["james"], "post_message", thread_id=env["tid"], text="@scene option 1, it's quicker")
    d = c.get(f"/api/messages/{mid2}", headers=env["james"]).json()["decision"]
    assert (d["status"], d["answer"]["choice"], d["answer"]["how"]) == ("settled", 1, "reply")

    # asking again replaces the earlier question; the asker is reminded of one still open
    mid3, _ = ask(env)
    mid4, _ = ask(env)
    d3 = c.get(f"/api/messages/{mid3}", headers=env["james"]).json()["decision"]
    assert (d3["status"], d3["answer"]["how"], d3["answer"]["message_id"]) == ("settled", "asked_again", mid4)
    text, _ = call(c, env["scene"], "post_message", thread_id=env["tid"], text="Rendering a test frame meanwhile.")
    assert f"Your decision [{mid4}] here is still open" in text
    # only the asker or who it's for can settle; a bad settle posts nothing
    text, err = call(c, env["editor"], "post_message", thread_id=env["tid"], text="Done", settles=mid4, choice=1)
    assert err and "Not posted" in text
    # the apps: someone it's for marks it decided, without a reply
    general = channel_id(c, env["james"], "general")
    r = c.post(f"/v1/workspaces/ws_1/decisions/post_{mid4}:settle", json={"text": "We went with FLUX on the call"},
               headers=env["james"])
    assert r.status_code == 200, r.text
    d = r.json()["ask"]
    assert d["state"] == "STATE_SETTLED" and d["answer"]["how"] == "HOW_MARKED" and "post" not in d["answer"]
    assert general


def test_requests_show_in_needs_you_too(env):
    """James, thread 649 [2356] (MB-73): an agent asking him to act, with no question mark, belongs in
    Needs you, as does a post that names him in `needs`; replying in the thread takes it off."""
    c, conn = env["c"], env["conn"]
    james = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    ask = lambda text, **kw: int(call(c, env["scene"], "post_message", thread_id=env["tid"], text=text,  # noqa: E731
                                      **kw)[0].split("[")[1].split("]")[0])
    run_it = ask("@james the permission check blocked it. **Run it yourself** in a terminal:\n```\nmb x\n```")
    fyi = ask("@james ✅ fixed and live, it's on your iPhone.")
    flagged = ask("Two setup steps are left on the Mac.", needs=["james"])
    kinds = {r["id"]: kind for r, kind in decisions.needs_you(conn, james)}
    assert kinds.get(run_it) == "request" and kinds.get(flagged) == "request" and fyi not in kinds
    # needs is for people
    text, err = call(c, env["scene"], "post_message", thread_id=env["tid"], text="x", needs=["editor"])
    assert err and "people" in text
    # his reply in the thread answers the newest; the earlier one stays until he answers it or marks it done
    call(c, env["james"], "post_message", thread_id=env["tid"], text="done")
    kinds = {r["id"]: kind for r, kind in decisions.needs_you(conn, james)}
    assert run_it in kinds and flagged not in kinds
    decisions.mark_done(conn, james, run_it)
    assert run_it not in {r["id"] for r, _ in decisions.needs_you(conn, james)}


def test_a_later_post_about_something_else_leaves_an_ask_in_needs_you(env):
    """MB-225 (James, thread 1018 [3160]): in 2318 shipwright asked him for the Grafana OTLP token
    ([3075]), then about MB-219 ([3077]); his reply about MB-219 hours later ([3138]) and his posts
    after it ([3151], [3152]) took the token's ask out of Needs you. It stays until he answers it."""
    c, conn = env["c"], env["conn"]
    james = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    post = lambda who, text: int(call(c, env[who], "post_message", thread_id=env["tid"],  # noqa: E731
                                      text=text)[0].split("[")[1].split("]")[0])
    token = post("scene", "@james one thing for you: make the OTLP token, then `/secrets add GRAFANA_OTLP`. Could you?")
    rule = post("scene", "@james MB-219 is blocked. If you want it, add the rule yourself.")
    post("editor", "Board updated: MB-219 is James's call.")
    ids = lambda: {r["id"] for r, _ in decisions.needs_you(conn, james)}  # noqa: E731
    assert {token, rule} <= ids()
    post("james", "@scene allowing that permission should be made through code")          # about MB-219
    assert token in ids() and rule not in ids()
    post("scene", "Done in code. If you'd rather keep the admin ones behind a prompt, say so.")
    post("james", "yeah lets allow everything but those")
    post("james", "but those calls should be available through the apps")
    assert token in ids()
    # a new ask from another agent, then his reply naming the scene: both newest asks are answered
    other = post("editor", "@james which cut goes first?")
    newer = post("scene", "@james the OTLP token still waits on you, could you add it?")
    post("james", "@scene added. editor: the wide one")
    assert newer not in ids() and other in ids()                       # the newest overall is scene's
