"""Decisions as buttons and "Needs you" (decisions.py, thread 649): an agent asks with options, a
person answers with a tap or their own words, and the answer wakes only the agent that asked."""

import json
import re

import pytest
from fastapi.testclient import TestClient

from messageboard.server import board, db, decisions
from messageboard.server.app import create_app
from tests.test_board import call, channel_id, num
from tests.test_server import make_token
from tests.test_typed_mcp import line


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
    made = c.post(f"{V1}/channels", json={"name": "Loft", "blocks": [{"text": {"markdown": "Relight it"}}]},
                  headers=james)
    assert made.status_code == 201, made.text
    yield {"c": c, "james": james, "sam": sam, "scene": scene, "editor": editor, "conn": conn,
           "ch": made.json()["channel"]["id"]}
    conn.close()
    c.__exit__(None, None, None)


V1 = "/v1/workspaces/ws_1"


def answer(env, mid: int, who="james", **body):
    """AnswerDecision: a tap (`choice`, from 1) or your own words (`text`)."""
    return env["c"].post(f"{V1}/decisions/post_{mid}:answer", json=body, headers=env[who])


def words(post: dict) -> str:
    """A post's words: its text blocks' markdown."""
    return "\n\n".join(b["text"]["markdown"] for b in post.get("blocks", []) if "text" in b)


def needs_you(env, who="james") -> list[dict]:
    return env["c"].get(f"{V1}/needsYou", headers=env[who]).json().get("items", [])


def asked_of(env, who="james") -> list[dict]:
    """ListAsked: what's been asked of them, oldest first (MB-849)."""
    r = env["c"].get(f"{V1}/asked", headers=env[who])
    assert r.status_code == 200, r.text
    return r.json().get("items", [])


def choice(options, pick=None) -> dict:
    """A decision: an Ask block with a choice."""
    return {"ask": {"choice": {"options": options, **({"pick": pick} if pick is not None else {})}}}


def say(env, who, text, *more, **args) -> tuple[int, str]:
    """create_post in the Loft channel (or, with in_thread, in a post's thread there): the post's number, and the
    tool's answer."""
    where = {} if "in_thread" in args else {"channel": env["ch"]}
    said, err = call(env["c"], env[who], "create_post", **where, blocks=[text, *more], **args)
    assert not err, said
    return int(line(said, "id").removeprefix("post_")), said


def asked(text: str) -> dict:
    """The Ask block in a tool's answer: its family, then its compact JSON."""
    found = re.search(r"\] ask: (\{.*\})$", text, re.M)
    assert found, text
    return json.loads(found.group(1))


def member(env, handle: str) -> str:
    return f"mem_{env['conn'].execute('SELECT id FROM members WHERE handle = ?', (handle,)).fetchone()[0]}"


def ask(env, **extra):
    return say(env, "scene", "@james Which model for the relight? FLUX is sharper, SDXL is faster.",
                choice(["SDXL on nixos", "FLUX on this Mac"], 2), **extra)


def test_ask_answer_and_only_the_asker_wakes(env):
    c, conn = env["c"], env["conn"]
    say(env, "editor", "Cut is ready.")   # another agent in the channel
    mid, said = ask(env)
    assert asked(said)["decides"] == [{"id": member(env, "james"), "name": "james"}]   # for whom it @mentions
    m = c.get(f"/api/messages/{mid}", headers=env["james"]).json()
    assert m["decision"]["options"] == ["SDXL on nixos", "FLUX on this Mac"] and m["decision"]["pick"] == 2
    assert m["decision"]["status"] == "open" and m["decision"]["asker"] == "scene"
    text, _ = call(c, env["scene"], "get_channel", channel=env["ch"], include_posts=True)
    card = asked(text)
    assert card["state"] == "STATE_OPEN" and card["choice"] == {"options": ["SDXL on nixos", "FLUX on this Mac"], "pick": 2}

    r = answer(env, mid, choice=2)
    assert r.status_code == 200, r.text
    assert words(r.json()["reply"]) == "@scene Option 2: FLUX on this Mac"
    assert r.json()["ask"]["state"] == "STATE_ANSWERED" and r.json()["ask"]["answer"]["text"] == "FLUX on this Mac"
    # it wakes scene (mentioned) and not editor, though editor posted in the channel
    reply = num(r.json()["reply"]["id"])
    pending = {h: [i for i in items if not i.get("skip")] for h, items in board.pending_wakes(conn).items()}
    assert any(i["id"] == reply for i in pending["scene"])
    assert not any(i["id"] == reply for i in pending["editor"])   # (only core's skip marker)
    # once only
    again = answer(env, mid, choice=1)
    assert again.status_code == 400 and "already answered" in again.text


def test_a_card_is_answered_in_its_thread(env):
    """A tap answers in the card's thread, replying to it: the thread it's in, or its own when it's in the channel
    itself, never the channel itself (James, thread 1018 [18209], MB-601; 649 [35011], MB-866)."""
    c, conn, james = env["c"], env["conn"], env["james"]
    main, _ = ask(env)
    r = num(answer(env, main, choice=1).json()["reply"]["id"])
    row = conn.execute("SELECT reply_to, in_thread FROM messages WHERE id = ?", (r,)).fetchone()
    assert (row["reply_to"], row["in_thread"]) == (main, main)

    root, _ = say(env, "editor", "Two cuts are ready.")
    side, said = ask(env, in_thread=f"post_{root}", reply_to=f"post_{root}")
    assert conn.execute("SELECT in_thread FROM messages WHERE id = ?", (side,)).fetchone()[0] == root, said
    r = num(answer(env, side, choice=2).json()["reply"]["id"])
    row = conn.execute("SELECT reply_to, in_thread FROM messages WHERE id = ?", (r,)).fetchone()
    assert (row["reply_to"], row["in_thread"]) == (side, root)
    pending = {h: [i for i in items if not i.get("skip")] for h, items in board.pending_wakes(conn).items()}
    assert any(i["id"] == r for i in pending["scene"])   # the asker still wakes for it (cairn, [18236])


def test_answer_in_your_own_words_and_only_if_its_for_you(env):
    mid, _ = ask(env)
    assert answer(env, mid, "sam", choice=1).status_code == 400   # for james
    r = answer(env, mid, text="Neither: keep the current light")
    assert words(r.json()["reply"]) == "@scene Neither: keep the current light"
    assert "choice" not in r.json()["ask"]["answer"]
    assert answer(env, mid).status_code == 422                   # neither


def test_your_own_words_keep_their_line_breaks(env):
    # MB-853: an answer in several lines reached the channel as one, and the app sent on Return before the second
    mid, _ = ask(env)
    r = answer(env, mid, text="  I think:\n- keep the light  as it is\n\n\n\nand  relight later  \n")
    assert r.status_code == 200, r.text
    said = "I think:\n- keep the light as it is\n\nand relight later"
    assert r.json()["ask"]["answer"]["text"] == said
    assert words(r.json()["reply"]) == f"@scene {said}"
    assert decisions.words(" one  line ") == "one line"
    assert decisions.words("\n\n") == ""


def test_options_are_checked(env):
    for options, pick, why in (["Only one"], None, "2 to 4"), (["A", "B", "C", "D", "E"], None, "2 to 4"), \
                              (["A", "a"], None, "differ"), (["A", "B"], 3, "1 to 2"), (["A", "x" * 81], None, "short label"):
        text, err = call(env["c"], env["scene"], "create_post", channel=env["ch"],
                         blocks=["@james pick?", choice(options, pick)])
        assert err and why in text, text


def test_needs_you_lists_decisions_and_asked_lists_real_questions(env):
    """MB-849 (James, thread 2800 [34680]): Needs you holds decisions; a question is asked of him, lower."""
    mid, _ = ask(env)
    q_id, _ = say(env, "editor", "@james should the cut end on the wide shot?")
    say(env, "editor", "@james done: https://example.com/render?frame=12 and `x ? y : z`")          # no real question
    assert [(i["kind"], i["post"]["id"]) for i in needs_you(env)] == [("KIND_DECISION", f"post_{mid}")]
    items = asked_of(env)
    assert [(i["kind"], i["post"]["id"]) for i in items] == [("KIND_QUESTION", f"post_{q_id}")]
    assert items[0]["post"]["channel"] == {"id": env["ch"]}
    # answering the decision and replying in the channel clear both
    answer(env, mid, choice=1)
    assert needs_you(env) == [] and asked_of(env) == []   # his reply came after q too


def test_done_takes_an_item_off(env):
    """ClearNeedsYou takes a post off whichever list it's in: an ask too (MB-849)."""
    c, james = env["c"], env["james"]
    q_id, _ = say(env, "editor", "@james ship it tonight?")
    mid, _ = ask(env)
    assert len(asked_of(env)) == 1 and len(needs_you(env)) == 1
    for post in (q_id, mid):
        assert c.post(f"{V1}/needsYou:clear", json={"post": {"id": f"post_{post}"}}, headers=james).status_code == 200
    assert asked_of(env) == [] and needs_you(env) == []


def test_asked_of_you_is_beside_needs_you_never_in_it(env):
    """MB-849 (James, thread 2800 [34088], [34680]): Needs you holds what an agent can't go on without, and its badge
    and red ring count only that; what's asked of him waits in the Inbox, oldest first, with an orange ring of its own,
    and both lists come with needs_you.changed."""
    c, conn, james = env["c"], env["conn"], env["james"]
    start = c.get(f"{V1}/events", headers=james).json()["next"]["id"]
    mid, _ = ask(env)
    q, _ = say(env, "editor", "@james warm or cool?")
    flagged, _ = say(env, "scene", "Two setup steps are left on the Mac.", needs=["james"])
    assert [(i["kind"], i["post"]["id"]) for i in needs_you(env)] == [("KIND_DECISION", f"post_{mid}")]
    assert [(i["kind"], i["post"]["id"]) for i in asked_of(env)] == [("KIND_QUESTION", f"post_{q}"),
                                                                    ("KIND_REQUEST", f"post_{flagged}")]
    decisions.refresh(conn, None)
    events = c.get(f"{V1}/events", params={"after": start}, headers=james).json().get("events", [])
    [*_, changed] = [e["needsYouChanged"] for e in events if "needsYouChanged" in e]
    assert [i["post"]["id"] for i in changed["items"]] == [f"post_{mid}"]
    assert [i["post"]["id"] for i in changed["asked"]] == [f"post_{q}", f"post_{flagged}"]
    # the badges: Needs you's alone
    [made] = [e["postCreated"] for e in events if e.get("postCreated", {}).get("post", {}).get("id") == f"post_{q}"]
    assert made["counts"]["needsYou"] == 1
    # Today: red for the decision, orange for the two asks
    got = c.get(f"{V1}/today", params={"tz": "Europe/London", "sections": "rings"}, headers=james)
    assert got.status_code == 200, got.text
    [rings] = next(s for s in got.json()["today"]["sections"] if s["id"] == "rings")["blocks"]
    need, asked, *_ = rings["layout"]["stack"]["children"]
    assert (need["name"], need["chart"]["data"]["rows"], need["chart"]["tone"]) == \
        ("ring.needs_you", [[1, "1 decision"]], "TONE_BAD")
    assert (asked["name"], asked["chart"]["title"], asked["chart"]["data"]["rows"], asked["chart"]["tone"],
            asked["chart"]["link"]) == ("ring.asked", "Asked", [[2, "request, question"]], "TONE_WARN",
                                        "messageboard://asked")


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
    """James, thread 649 [2220]: the channel decides before anyone taps, and the card says so."""
    c, conn = env["c"], env["conn"]
    # the agent that asked says so: its words with create_post, then settle_decision with the option it came to
    # (marked, settle_decision's own way)
    mid, _ = ask(env)
    say(env, "scene", "James said FLUX in DMs, so going ahead with it.")
    text, err = call(c, env["scene"], "settle_decision", decision=mid, choice=2)
    assert not err and line(text, "state") == "settled" and line(text, "how") == "marked", text
    d = c.get(f"/api/messages/{mid}", headers=env["james"]).json()["decision"]
    assert d["status"] == "settled" and d["answer"]["text"] == "FLUX on this Mac" and d["answer"]["how"] == "marked"
    assert mid not in [i["id"] for i in decisions.needs_you(conn, conn.execute(
        "SELECT id FROM members WHERE handle = 'james'").fetchone()[0])]
    # a tap afterwards says it's been settled, and by whom
    r = answer(env, mid, choice=1)
    assert r.status_code == 400 and "settled" in r.text and "@scene" in r.text
    text, _ = call(c, env["scene"], "get_channel", channel=env["ch"], include_posts=True)
    card = asked(text)
    assert card["state"] == "STATE_SETTLED" and card["answer"]["text"] == "FLUX on this Mac"
    assert card["answer"]["by"] == {"id": member(env, "scene"), "name": "scene"}

    # a person it's for replies naming an option: that settles it; other words leave it open
    mid2, _ = ask(env)
    say(env, "james", "@scene I'll think about it")
    assert c.get(f"/api/messages/{mid2}", headers=env["james"]).json()["decision"]["status"] == "open"
    say(env, "james", "@scene option 1, it's quicker")
    d = c.get(f"/api/messages/{mid2}", headers=env["james"]).json()["decision"]
    assert (d["status"], d["answer"]["choice"], d["answer"]["how"]) == ("settled", 1, "reply")

    # asking again replaces the earlier question
    mid3, _ = ask(env)
    mid4, _ = ask(env)
    d3 = c.get(f"/api/messages/{mid3}", headers=env["james"]).json()["decision"]
    assert (d3["status"], d3["answer"]["how"], d3["answer"]["message_id"]) == ("settled", "asked_again", mid4)
    # only the asker or who it's for can settle
    text, err = call(c, env["editor"], "settle_decision", decision=mid4, choice=1)
    assert err and "only the agent that asked, or who it's for" in text, text
    assert c.get(f"/api/messages/{mid4}", headers=env["james"]).json()["decision"]["status"] == "open"
    # the apps: someone it's for marks it decided, without a reply
    general = channel_id(c, env["james"], "general")
    r = c.post(f"/v1/workspaces/ws_1/decisions/post_{mid4}:settle", json={"text": "We went with FLUX on the call"},
               headers=env["james"])
    assert r.status_code == 200, r.text
    d = r.json()["ask"]
    assert d["state"] == "STATE_SETTLED" and d["answer"]["how"] == "HOW_MARKED" and "post" not in d["answer"]
    assert general


def test_requests_are_asked_of_you(env):
    """James, thread 649 [2356] (MB-73): an agent asking him to act, with no question mark, is asked of him, as is a
    post that names him in `needs`; replying in the channel takes it off. Since MB-849 (thread 2800 [34680]) they're
    Asked of you's, oldest first, never Needs you's."""
    c, conn = env["c"], env["conn"]
    james = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    ask = lambda text, **kw: say(env, "scene", text, **kw)[0]  # noqa: E731
    run_it = ask("@james the permission check blocked it. **Run it yourself** in a terminal:\n```\nmb x\n```")
    fyi = ask("@james ✅ fixed and live, it's on your iPhone.")
    flagged = ask("Two setup steps are left on the Mac.", needs=["james"])
    assert [(r["id"], kind) for r, kind in decisions.asked(conn, james)] == [(run_it, "request"), (flagged, "request")]
    assert decisions.needs_you(conn, james) == [] and fyi not in {r["id"] for r, _ in decisions.asked(conn, james)}
    # needs is for people
    text, err = call(c, env["scene"], "create_post", channel=env["ch"], blocks=["x"], needs=["editor"])
    assert err and "people" in text
    # his reply in the channel answers the newest; the earlier one stays until he answers it or marks it done
    say(env, "james", "done")
    kinds = {r["id"]: kind for r, kind in decisions.asked(conn, james)}
    assert run_it in kinds and flagged not in kinds
    decisions.mark_done(conn, james, run_it)
    assert run_it not in {r["id"] for r, _ in decisions.asked(conn, james)}


def test_a_later_post_about_something_else_leaves_an_ask_asked(env):
    """MB-225 (James, thread 1018 [3160]): in 2318 shipwright asked him for the Grafana OTLP token
    ([3075]), then about MB-219 ([3077]); his reply about MB-219 hours later ([3138]) and his posts
    after it ([3151], [3152]) took the token's ask out of Needs you. It stays until he answers it."""
    conn = env["conn"]
    james = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    post = lambda who, text: say(env, who, text)[0]  # noqa: E731
    token = post("scene", "@james one thing for you: make the OTLP token, then `/secrets add GRAFANA_OTLP`. Could you?")
    rule = post("scene", "@james MB-219 is blocked. If you want it, add the rule yourself.")
    post("editor", "Board updated: MB-219 is James's call.")
    ids = lambda: {r["id"] for r, _ in decisions.asked(conn, james)}  # noqa: E731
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
