"""A form command's card (MB-1190; James, thread 649 [115671], [115676]): `/tally add work`, run from a person's app,
leaves one post where it was typed, In progress from the start, and core moves that same post as its sign-in or typed
key goes: done, failed with why, cancelled by whoever ran it, or expired. Never a second post."""

import json

import pytest

from messageboard.server import db, form_cards, sign_ins
from tests.conftest import put_in_catalogue
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_ext_commands import ACCOUNTS, TALLY, counts, got, installed, ran, say, words
from tests.test_oauth import callback
from tests.test_server import make_token
from tests.test_sign_ins import answer, claim, finish, setup, start
from tests.test_v1 import app_token, ok

WS = "/v1/workspaces/ws_1"


@pytest.fixture
def tally(env):  # noqa: F811
    """Tally, with its Counter account form, on studio, whose key is approved; James's iPhone."""
    put_in_catalogue(env["data"] / "board.db", {"extension.toml": TALLY + ACCOUNTS})
    env["conn"], env["iphone"] = setup(env)
    installed(env)
    return env


def run(env, args: str, who=None, **where):
    """RunCommand `/tally <args>`, in `where` (channel, inThread)."""
    return env["client"].post(f"{WS}/commands/tally:run", json={"args": args, **where}, headers=who or env["iphone"])


def card_in(env, ch: str, args="add work", **where) -> str:
    r = run(env, args, channel={"id": ch}, **where)
    assert r.status_code == 200, r.text
    return r.json()["post"]["id"]


def cancel(env, post: str, who=None):
    return env["client"].post(f"{WS}/commands:cancel", json={"post": {"id": post}}, headers=who or env["iphone"])


def posts(env, ch: str) -> list[dict]:
    """The channel's posts, but the one it was made with."""
    got_ = ok(env["client"].get(f"{WS}/posts", headers=env["iphone"], params={"channel": ch, "limit": 50}))["posts"]
    return [p for p in got_ if p["blocks"][0].get("text", {}).get("markdown") != "hi"]


def ana(env) -> dict:
    """Ana's app, a member who can see the channel's posts."""
    if "ana" not in env:
        make_token(env["data"], "ana", "member", "human")
        env["ana"] = app_token(env["data"], "ana", "ana-iphone")
    return env["ana"]


def sweep(env) -> None:
    conn = db.connect(env["data"] / "board.db")
    try:
        form_cards.sweep(conn)
    finally:
        conn.close()


def back(env, sql: str, *args) -> None:
    env["conn"].execute(sql, args)
    env["conn"].commit()


def test_a_sign_in_from_its_card_ends_on_that_card(tally):
    c, mac = tally["client"], tally["mac"]
    ch = counts(tally)
    post = card_in(tally, ch)
    p = got(tally, post)
    a = ran(p["post"])
    assert words(p["post"]) == "Adding work to Tally (james): in progress."
    assert (a["state"], a["form"], a["label"], a["text"], a["machine"]["name"]) == (
        "STATE_RUNNING", "account", "work", "/tally add work", "studio")
    assert "signIn" not in a and "cancelled" not in a and "expired" not in a
    assert [b for b in p["post"]["blocks"] if "extensionAnswer" not in b] == [p["post"]["blocks"][0]]   # words, card

    # the app's form starts the sign-in with the card: its channel is ignored, the card follows it
    r = start(c, tally["iphone"], "tally", ["studio"], form="account", label="work", post={"id": post},
              channel={"id": ch})
    assert r.status_code == 201, r.text
    sid = r.json()["signIn"]["id"]
    p = got(tally, post)
    assert ran(p["post"])["signIn"] == {"id": sid}
    assert next(s for s in p["linked"]["signIns"] if s["id"] == sid)["state"] != "STATE_DONE"   # its summary

    finish(c, mac, claim(c, mac, "credential.sign_in"), {"url": "https://tally.example/x", "item": "tally.work"})
    assert ran(got(tally, post)["post"])["state"] == "STATE_RUNNING"
    assert answer(c, tally["iphone"], sid, "c0de").status_code == 200
    finish(c, mac, claim(c, mac, "credential.code"), {"item": "tally.work", "version": 1})

    p = got(tally, post)
    assert ran(p["post"])["state"] == "STATE_DONE" and words(p["post"]) == "Tally is signed in as work."
    assert next(s for s in p["linked"]["signIns"] if s["id"] == sid)["state"] == "STATE_DONE"
    assert [x["id"] for x in posts(tally, ch)] == [post]                          # the same post, never a second
    # a done card takes no other sign-in
    assert start(c, tally["iphone"], "tally", ["studio"], form="account", label="work",
                 post={"id": post}).status_code == 409


def test_a_failed_sign_in_says_why_and_try_again_moves_the_same_card(tally):
    c, mac = tally["client"], tally["mac"]
    ch = counts(tally)
    post = card_in(tally, ch)
    start(c, tally["iphone"], "tally", ["studio"], form="account", label="work", post={"id": post})
    finish(c, mac, claim(c, mac, "credential.sign_in"), status="failed", message="the counter refused the key")
    a = ran(got(tally, post)["post"])
    assert (a["state"], a["error"]) == ("STATE_FAILED", "The counter refused the key.")
    assert words(got(tally, post)["post"]) == "Adding work to Tally didn't work: The counter refused the key."

    # Try again: the same form and card, back to In progress, then done
    sid = start(c, tally["iphone"], "tally", ["studio"], form="account", label="work",
                post={"id": post}).json()["signIn"]["id"]
    a = ran(got(tally, post)["post"])
    assert a["state"] == "STATE_RUNNING" and "error" not in a and a["signIn"] == {"id": sid}
    finish(c, mac, claim(c, mac, "credential.sign_in"), {"url": "https://tally.example/x", "item": "tally.work"})
    answer(c, tally["iphone"], sid, "c0de")
    finish(c, mac, claim(c, mac, "credential.code"), {"item": "tally.work", "version": 1})
    assert ran(got(tally, post)["post"])["state"] == "STATE_DONE"
    assert [x["id"] for x in posts(tally, ch)] == [post]


def test_cancelled_by_whoever_ran_it_and_nothing_stored_after(tally):
    c, mac = tally["client"], tally["mac"]
    ch = counts(tally)
    post = card_in(tally, ch)
    sid = start(c, tally["iphone"], "tally", ["studio"], form="account", label="work",
                post={"id": post}).json()["signIn"]["id"]
    finish(c, mac, claim(c, mac, "credential.sign_in"), {"url": "https://tally.example/x", "item": "tally.work"})

    # someone else can't cancel it, nor start a sign-in on it
    assert cancel(tally, post, ana(tally)).status_code == 403
    assert start(c, ana(tally), "tally", ["studio"], form="account", label="work", post={"id": post}).status_code == 403
    assert ran(got(tally, post)["post"])["state"] == "STATE_RUNNING"

    r = cancel(tally, post)
    assert r.status_code == 200, r.text
    assert r.json()["post"]["id"] == post
    a = ran(got(tally, post)["post"])
    assert (a["state"], a["cancelled"]) == ("STATE_FAILED", True) and "expired" not in a
    assert words(got(tally, post)["post"]) == "Adding work to Tally was cancelled."
    assert cancel(tally, post).status_code == 200                                # again: as it is, not an error
    assert ran(got(tally, post)["post"])["cancelled"] is True

    # the code that comes after is refused, and its node has nothing to store
    assert answer(c, tally["iphone"], sid, "c0de").status_code == 409
    assert c.post("/v1/node/requests/claim", json={"kinds": ["credential.code"], "machine": "studio"},
                  headers=mac).json() is None
    assert ran(got(tally, post)["post"])["cancelled"] is True
    assert [x["id"] for x in posts(tally, ch)] == [post]


def test_a_redirect_that_comes_back_after_a_cancel_stores_nothing(tally):
    c, mac = tally["client"], tally["mac"]
    post = card_in(tally, counts(tally))
    start(c, tally["iphone"], "tally", ["studio"], form="account", label="work", post={"id": post})
    state = "St8-" + "k" * 28
    finish(c, mac, claim(c, mac, "credential.sign_in"),
           {"url": "https://board.example/oauth/go/x", "item": "tally.work", "state": state})
    assert cancel(tally, post).status_code == 200
    back_ = callback(c, state=state, code="4/c0de")
    assert "finish-sign-in#" not in back_.headers.get("location", "")              # no token to finish with
    assert c.post("/v1/node/requests/claim", json={"kinds": ["credential.code"], "machine": "studio"},
                  headers=mac).json() is None
    assert ran(got(tally, post)["post"])["cancelled"] is True


def test_a_card_nobody_finishes_expires(tally):
    c, mac = tally["client"], tally["mac"]
    ch = counts(tally)
    # a form opened and left: 30 minutes after its card
    left = card_in(tally, ch)
    back(tally, "UPDATE form_cards SET started_at = started_at - ? WHERE post_id = ?", form_cards.UNSTARTED + 1,
         int(left[5:]))
    # a sign-in nobody finished: at its own give-up time
    post = card_in(tally, ch, "add home")
    sid = start(c, tally["iphone"], "tally", ["studio"], form="account", label="home",
                post={"id": post}).json()["signIn"]["id"]
    finish(c, mac, claim(c, mac, "credential.sign_in"), {"url": "https://tally.example/x", "item": "tally.home"})
    sweep(tally)
    assert ran(got(tally, post)["post"])["state"] == "STATE_RUNNING"
    back(tally, "UPDATE sign_ins SET created_at = created_at - ? WHERE id = ?", sign_ins.GIVE_UP + 1, int(sid[4:]))
    sweep(tally)
    for p, label in ((left, "work"), (post, "home")):
        a = ran(got(tally, p)["post"])
        assert (a["state"], a["expired"]) == ("STATE_FAILED", True) and "cancelled" not in a
        assert words(got(tally, p)["post"]) == f"Adding {label} to Tally expired."
    # Try again from an expired card
    assert start(c, tally["iphone"], "tally", ["studio"], form="account", label="work",
                 post={"id": left}).status_code == 201
    assert ran(got(tally, left)["post"])["state"] == "STATE_RUNNING"


def test_in_a_thread_the_card_is_a_reply_there(tally):
    ch = counts(tally)
    first = say(tally, ch, "the counter's key is in the drawer").json()["post"]["id"]
    post = card_in(tally, ch, inThread={"id": first})
    p = got(tally, post)["post"]
    assert p["inThread"]["id"] == first and ran(p)["state"] == "STATE_RUNNING"
    assert [x["id"] for x in posts(tally, ch)] == [first]          # not in the channel itself
    assert cancel(tally, post).status_code == 200
    assert ran(got(tally, post)["post"])["cancelled"] is True


def test_a_typed_key_is_added_on_its_card(tally):
    c = tally["client"]
    ch = counts(tally)
    post = card_in(tally, ch)
    r = c.post(f"{WS}/secrets/tally.work/versions", headers=tally["iphone"],
               json={"post": {"id": post}, "channel": {"id": ch}})
    assert r.status_code == 201, r.text
    version = r.json()["secretVersion"]["id"]
    assert ran(got(tally, post)["post"])["state"] == "STATE_RUNNING"
    seal = {"seals": [{"machine": {"name": "studio"}, "sealed": "SEALED"}]}
    assert c.post(f"{WS}/secrets/tally.work/versions/{version}:seal", headers=tally["iphone"],
                  json=seal).status_code == 200
    p = got(tally, post)["post"]
    assert ran(p)["state"] == "STATE_DONE" and words(p) == "Added work to Tally."
    assert [x["id"] for x in posts(tally, ch)] == [post]                          # no announcement besides it

    # another extension's item isn't this card's; one cancelled before it's sealed can't be sealed
    other = card_in(tally, ch, "add home")
    assert c.post(f"{WS}/secrets/rota.home/versions", headers=tally["iphone"],
                  json={"post": {"id": other}}).status_code == 400
    version = c.post(f"{WS}/secrets/tally.home/versions", headers=tally["iphone"],
                     json={"post": {"id": other}}).json()["secretVersion"]["id"]
    assert cancel(tally, other).status_code == 200
    assert c.post(f"{WS}/secrets/tally.home/versions/{version}:seal", headers=tally["iphone"],
                  json=seal).status_code == 409
    assert ran(got(tally, other)["post"])["cancelled"] is True


def test_agents_keep_the_form_error(tally):
    ch = counts(tally)
    r = run(tally, "add work", who=tally["scene"], channel={"id": ch})
    assert r.status_code == 400 and "in the app" in r.text
    assert tally["conn"].execute("SELECT COUNT(*) FROM form_cards").fetchone()[0] == 0
    # a card's post id that isn't a form card is refused where a card is asked for
    plain = say(tally, ch, "hello").json()["post"]["id"]
    assert start(tally["client"], tally["iphone"], "tally", ["studio"], form="account", label="work",
                 post={"id": plain}).status_code == 404


def test_cancel_stops_a_verb_still_running(tally):
    c = tally["client"]
    ch = counts(tally)
    r = run(tally, "bump 3", channel={"id": ch})
    assert r.status_code == 200, r.text
    post = r.json()["post"]["id"]
    assert ran(got(tally, post)["post"])["state"] == "STATE_RUNNING"
    assert cancel(tally, post, ana(tally)).status_code == 403
    assert cancel(tally, post).status_code == 200
    a = ran(got(tally, post)["post"])
    assert (a["state"], a["cancelled"]) == ("STATE_FAILED", True)
    job = tally["conn"].execute("SELECT status FROM requests WHERE kind = 'tally.bump'").fetchone()
    assert job["status"] == "cancelled"
    # its node's late answer changes nothing
    rid = tally["conn"].execute("SELECT id FROM requests WHERE kind = 'tally.bump'").fetchone()[0]
    c.patch(f"/api/requests/{rid}", json={"status": "done", "result": {"text": "Bumped."}}, headers=tally["mac"])
    a = ran(got(tally, post)["post"])
    assert (a["state"], a["cancelled"]) == ("STATE_FAILED", True)
    assert "Bumped" not in json.dumps(got(tally, post))


def test_the_label_typed_in_the_form_reaches_the_card(tally):
    c, mac = tally["client"], tally["mac"]
    ch = counts(tally)
    post = card_in(tally, ch, "add")                                       # no label typed after the verb
    assert "label" not in ran(got(tally, post)["post"])
    sid = start(c, tally["iphone"], "tally", ["studio"], form="account", label="aurelio",
                post={"id": post}).json()["signIn"]["id"]
    assert ran(got(tally, post)["post"])["label"] == "aurelio"
    assert words(got(tally, post)["post"]) == "Adding aurelio to Tally (james): in progress."
    finish(c, mac, claim(c, mac, "credential.sign_in"), {"url": "https://tally.example/x", "item": "tally.aurelio"})
    answer(c, tally["iphone"], sid, "c0de")
    finish(c, mac, claim(c, mac, "credential.code"), {"item": "tally.aurelio", "version": 1})
    assert words(got(tally, post)["post"]) == "Tally is signed in as aurelio."

    # a typed key: the label its item names
    key = card_in(tally, ch, "add")
    version = c.post(f"{WS}/secrets/tally.home/versions", headers=tally["iphone"],
                     json={"post": {"id": key}}).json()["secretVersion"]["id"]
    assert ran(got(tally, key)["post"])["label"] == "home"
    assert c.post(f"{WS}/secrets/tally.home/versions/{version}:seal", headers=tally["iphone"],
                  json={"seals": [{"machine": {"name": "studio"}, "sealed": "SEALED"}]}).status_code == 200
    assert words(got(tally, key)["post"]) == "Added home to Tally."


def test_the_cli_keeps_the_form_error(tally):
    """A person's CLI token is kind app as the apps' are: its client says so by its User-Agent, and a card it could
    never finish isn't made."""
    ch = counts(tally)
    r = tally["client"].post(f"{WS}/commands/tally:run", json={"args": "add work", "channel": {"id": ch}},
                             headers={**tally["iphone"], "User-Agent": "pointman/0.9.3"})
    assert r.status_code == 400 and "in the app" in r.text, r.text
    assert tally["conn"].execute("SELECT COUNT(*) FROM form_cards").fetchone()[0] == 0
    # Next's client (pointman-client/…) is an app
    r = tally["client"].post(f"{WS}/commands/tally:run", json={"args": "add work", "channel": {"id": ch}},
                             headers={**tally["iphone"], "User-Agent": "pointman-client/0.9.3"})
    assert r.status_code == 200, r.text


def test_a_key_typed_on_the_line_never_reaches_the_card(tally):
    """`/tally add work <key>`: the card is the channel's to see, so a word left over is refused without repeating it,
    and the card's line is what was understood, never what was typed (loupe, [116303])."""
    ch = counts(tally)
    key = "sk-ant-api03-Zq9" + "x" * 40
    for args in (f"add work {key}", f"add work {key} studio", f"add name=work {key}", f"add {key}"):
        r = run(tally, args, channel={"id": ch})
        assert r.status_code == 400, (args, r.text)
        assert key[:12] not in r.text, (args, r.text)
    assert tally["conn"].execute("SELECT COUNT(*) FROM form_cards").fetchone()[0] == 0
    assert not tally["conn"].execute("SELECT id FROM messages WHERE body LIKE ? OR meta LIKE ?",
                                     (f"%{key[:12]}%", f"%{key[:12]}%")).fetchall()
    # what's understood still works: the label, the machine named last, name=
    for args, line in (("add work studio", "/tally add work"), ("add name=Home", "/tally add home"), ("add", "/tally add")):
        assert ran(got(tally, card_in(tally, ch, args))["post"])["text"] == line, args


def test_a_short_key_typed_alone_is_refused_by_the_forms_pattern(env):  # noqa: F811
    """`/tally add <key>` with a key short enough to pass as a label: a form whose key has its own pattern refuses a
    label that matches it, without repeating it (shipwright, [116633]); an ordinary label still makes the card."""
    keyed = ACCOUNTS.replace('item = "tally.{label}"', 'item = "tally.{label}"\nvalue = "tk-[a-z0-9]{6,}"')
    put_in_catalogue(env["data"] / "board.db", {"extension.toml": TALLY + keyed})
    env["conn"], env["iphone"] = setup(env)
    installed(env)
    ch = counts(env)
    for args in ("add tk-ab12cd34", "add name=tk-ab12cd34", "add tk-ab12cd34 studio"):
        r = run(env, args, channel={"id": ch})
        assert r.status_code == 400 and "Put the key in the form" in r.text, (args, r.text)
        assert "ab12cd34" not in r.text, (args, r.text)
    assert env["conn"].execute("SELECT COUNT(*) FROM form_cards").fetchone()[0] == 0
    assert not env["conn"].execute("SELECT id FROM messages WHERE body LIKE '%ab12cd34%' OR meta LIKE '%ab12cd34%'"
                                   ).fetchall()
    for args, line in (("add work", "/tally add work"), ("add tk", "/tally add tk")):    # not the key's shape
        assert ran(got(env, card_in(env, ch, args))["post"])["text"] == line, args
