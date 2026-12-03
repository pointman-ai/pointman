"""Sign-ins as cards in posts: a go link or a bare `sgn_N` in a post's words names a sign-in of the workspace, an
extension's account or an MCP server's alike; the post's Linked carries its SignInSummary, never the go link's hash; and
a change to the sign-in changes the posts that name it (`updated_at`, never `edited_at`)."""

import hashlib
import json

import pytest

from messageboard.server import db, names, oauth, text_refs
from tests import both_cores
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_oauth import callback, finish_token
from tests.test_server import make_token
from tests.test_sign_ins import BASE, claim, finish, setup, sign_in, start
from tests.test_typed_posts import channel, create
from tests.test_v1 import app_token


def go(state: str) -> tuple[str, str]:
    h = hashlib.sha256(state.encode()).hexdigest()
    return h, f"https://board.example/oauth/go/{h}"


def read(c, who, post: str) -> dict:
    r = c.get(f"{BASE}/posts/{post}", headers=who)          # GetPost
    assert r.status_code == 200, r.text
    return r.json()


def card(got: dict, sid: str) -> dict:
    return next(s for s in got["linked"]["signIns"] if s["id"] == sid)


def ref_to(got: dict, sid: str) -> dict:
    return next(r for r in got["activity"]["refs"] if r.get("object", {}).get("signIn", {}).get("id") == sid)


def times(conn, post: str) -> tuple:
    r = conn.execute("SELECT updated_at, edited_at FROM messages WHERE id = ?", (int(post.split("_")[1]),)).fetchone()
    return r["updated_at"], r["edited_at"]


def test_an_accounts_go_link_is_its_card_from_waiting_to_done(env, monkeypatch):  # noqa: F811
    c, mac, scene = env["client"], env["mac"], env["scene"]
    monkeypatch.setattr(oauth, "CALLBACK_WAIT", 0.5)                 # FinishSignIn's wait for the node
    conn, app = setup(env)
    state = "St8-" + "c" * 28
    h, link = go(state)
    sid = start(c, app, "google", ["studio"], form="account", label="work").json()["signIn"]["id"]
    finish(c, mac, claim(c, mac, "credential.sign_in"),
           {"url": link, "provider_url": "https://accounts.google.com/o/oauth2/v2/auth?state=" + state,
            "item": "google.work", "state": state})

    ch = channel(c, app)
    post = create(c, scene, ch, f"Sign in to Drive so I can read the folder: {link}").json()["post"]["id"]
    got = read(c, app, post)
    assert ref_to(got, sid)["state"] == "STATE_OPEN"
    s = card(got, sid)
    assert (s["state"], s["service"], s["serviceName"], s["machine"]["name"]) == ("STATE_WAITING",
                                                                                   {"id": "google"}, "google", "studio")
    assert s["person"]["id"].startswith("mem_") and "agent" not in s and "account" not in s and "doneAt" not in s
    assert s["expiresAt"].endswith("Z")
    assert any(m["id"] == s["person"]["id"] for m in got["linked"]["members"])       # whose it is: a summary too
    assert h not in json.dumps({k: v for k, v in got.items() if k != "post"}).replace(link, "")   # only as written

    # back from Google: finishing, and the post changed with it, not edited
    before = times(conn, post)
    token = finish_token(callback(c, state=state, code="4/c0de"))
    assert card(read(c, app, post), sid)["state"] == "STATE_FINISHING"
    after = times(conn, post)
    assert after[0] > (before[0] or 0) and after[1] == before[1] is None

    # James's app finishes it and his node stores it: done, as which account and when
    assert c.post(f"{BASE}/signIns:finish", json={"token": token}, headers=app).status_code == 200
    assert card(read(c, app, post), sid)["state"] == "STATE_FINISHING"
    finish(c, mac, claim(c, mac, "credential.code"), {"item": "google.work", "version": 1})
    s = card(read(c, app, post), sid)
    assert (s["state"], s["account"]) == ("STATE_DONE", "work") and s["doneAt"].endswith("Z")
    assert ref_to(read(c, app, post), sid)["state"] == "STATE_DONE"
    assert times(conn, post)[1] is None

    # a guest gets the card, but not which account it is
    conn.execute("UPDATE workspace_members SET role = 'guest' WHERE member_id = "
                 "(SELECT id FROM members WHERE handle = 'scene')")
    s = card(read(c, scene, post), sid)
    assert s["state"] == "STATE_DONE" and "account" not in s and card(read(c, app, post), sid)["account"] == "work"


def test_an_mcp_servers_sign_in_has_a_number_of_the_same_sequence(env):  # noqa: F811
    c, scene = env["client"], env["scene"]
    conn, app = setup(env)
    account = start(c, app, "google", ["studio"], form="account", label="work").json()["signIn"]["id"]
    james = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    agent = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
    names.machine_number(conn, "studio", make=True)
    with db.transaction(conn):
        oauth.register(conn, state="p" * 32, extension="paypal", machine="studio", person_id=james, started_by=agent,
                       url="https://paypal.example/authorize")
        oauth.register(conn, state="m" * 32, extension="mercury", machine="studio", person_id=james,
                       started_by=agent, url="https://mercury.example/authorize")
    paypal, mercury = (f"sgn_{conn.execute('SELECT id FROM oauth_states WHERE extension = ?', (e,)).fetchone()[0]}"
                       for e in ("paypal", "mercury"))
    assert len({account, paypal, mercury}) == 3                  # one sequence: never two things

    ch = channel(c, app)
    post = create(c, scene, ch, f"1. PayPal: {go('p' * 32)[1]}\n2. Mercury: {go('m' * 32)[1]}").json()["post"]["id"]
    got = read(c, app, post)
    p, m = card(got, paypal), card(got, mercury)
    assert (p["state"], p["serviceName"], p["agent"]["id"]) == ("STATE_WAITING", "paypal", f"mem_{agent}")
    assert m["state"] == "STATE_WAITING"

    # PayPal refused (the person cancelled): failed, in a person's words; Mercury's link ran out: expired
    callback(c, state="p" * 32, error="access_denied")
    conn.execute("UPDATE oauth_states SET expires_at = 1 WHERE extension = 'mercury'")
    conn.commit()
    got = read(c, app, post)
    assert (card(got, paypal)["state"], card(got, paypal)["error"]) == ("STATE_FAILED",
                                                                        "You cancelled on paypal's page.")
    assert card(got, mercury)["state"] == "STATE_EXPIRED" and "error" not in card(got, mercury)
    # only OAuth's refusal codes read as the person cancelling; other words are said as they are
    conn.execute("UPDATE oauth_states SET expires_at = 9e9, used_at = NULL, error = NULL WHERE extension = 'mercury'")
    conn.commit()
    callback(c, state="m" * 32, error="invalid_scope", error_description="scope denied by policy")
    assert card(read(c, app, post), mercury)["error"] == "Scope denied by policy."

    # GetSignIn takes either kind: its person's, the same 404 for anyone else
    assert sign_in(c, app, paypal)["state"] == "STATE_FAILED"
    make_token(env["data"], "ana", "member", "human")
    ana = app_token(env["data"], "ana", "ana-iphone")
    assert c.get(f"{BASE}/signIns/{paypal}", headers=ana).status_code == 404
    assert c.get(f"{BASE}/signIns/{paypal}", headers=ana).json() == c.get(f"{BASE}/signIns/sgn_999999",
                                                                          headers=ana).json()

    # one registered for another workspace's machine is that workspace's: this one's post names nothing now
    conn.execute("UPDATE oauth_states SET workspace_id = 2 WHERE extension = 'paypal'")
    conn.commit()
    with db.transaction(conn):
        text_refs.store(conn, 1, "post", int(post.split("_")[1]), go("p" * 32)[1])
    assert paypal not in json.dumps(read(c, app, post)["linked"])


def test_only_this_workspaces_sign_ins_are_named(env):  # noqa: F811
    c, mac = env["client"], env["mac"]
    conn, app = setup(env)
    state = "St8-" + "w" * 28
    h, link = go(state)
    sid = start(c, app, "google", ["studio"], form="account", label="work").json()["signIn"]["id"]
    finish(c, mac, claim(c, mac, "credential.sign_in"), {"url": link, "item": "google.work", "state": state})
    n = sid[4:]
    text = f"{link} and {sid} and https://board.example/oauth/go/{'0' * 64}"
    assert [(f["kind"], f["target"]) for f in text_refs.find(conn, 1, text)] == [
        ("sign_in", n), ("sign_in", n), ("link", f"https://board.example/oauth/go/{'0' * 64}")]
    # another workspace's go link or id names nothing there
    assert [f["kind"] for f in text_refs.find(conn, 2, text)] == ["link", "link"]


def test_a_forms_sign_in_started_in_a_channel_is_posted_there_once_done(env):  # noqa: F811
    c, mac = env["client"], env["mac"]
    conn, app = setup(env)
    ch = channel(c, app)
    r = start(c, app, "rota", ["studio"], form="account", label="work", channel={"id": ch})
    assert r.status_code == 201, r.text
    sid = r.json()["signIn"]["id"]
    finish(c, mac, claim(c, mac, "credential.sign_in"), {"url": "https://rota.example/x", "item": "rota.work"})
    c.post(f"{BASE}/signIns/{sid}:answer", json={"code": "c0de"}, headers=app)
    finish(c, mac, claim(c, mac, "credential.code"), {"item": "rota.work", "version": 1})

    posts = c.get(f"{BASE}/posts", headers=app, params={"channel": ch, "limit": 50}).json()["posts"]
    done = [p for p in posts if sid in json.dumps(p)]
    assert len(done) == 1
    assert done[0]["blocks"][0]["text"]["markdown"] == f"Signed in to rota as work on studio. {sid}"
    got = read(c, app, done[0]["id"])
    assert card(got, sid)["state"] == "STATE_DONE" and got["post"]["author"] == card(got, sid)["person"]

    # a channel that isn't one you can post in is refused
    assert start(c, app, "rota", ["studio"], form="account", label="home",
                 channel={"id": "ch_999999"}).status_code == 404


@pytest.mark.both_cores
def test_the_rust_core_hands_a_post_naming_a_sign_in_to_python(env):  # noqa: F811
    """The Rust core resolves no sign-ins: an inbox whose posts name one is Python's answer, with the card."""
    c, scene = env["client"], env["scene"]
    conn, app = setup(env)
    james = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    names.machine_number(conn, "studio", make=True)
    with db.transaction(conn):
        oauth.register(conn, state="r" * 32, extension="paypal", machine="studio", person_id=james, started_by=None,
                       url="https://paypal.example/authorize")
    sid = f"sgn_{conn.execute('SELECT id FROM oauth_states').fetchone()[0]}"
    ch = channel(c, app)
    create(c, scene, ch, f"@james sign in to PayPal: {go('r' * 32)[1]}")
    r = c.get(f"{BASE}/inbox", headers=env["james"])
    assert r.status_code == 200, r.text
    if both_cores.CORE == "rust":
        (core,) = both_cores.LIVE.values()          # Rust takes the inbox, and hands this one to Python
        assert any(call.endswith(".ListInbox") for call in core.calls) and r.headers["x-pointman-core"] == "python"
    assert card(r.json(), sid)["state"] == "STATE_WAITING"
