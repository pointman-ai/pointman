"""The card `/add`, `/remove`, `/upgrade` and `/sign-in` leave where they're run (MB-1190 part 2; loupe, thread 649
[115959]): one post, In progress, then what happened machine by machine. With no channel, the private reply only."""

from urllib.parse import urlparse

from messageboard.server import db, job_cards
from tests.fake_waker import channel
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_extension_releases import gh  # noqa: F401  (gh is a fixture)
from tests.test_node_adds_extensions import node_token
from tests.test_oauth import follow_sign_in, node  # noqa: F401  (node is a fixture)
from tests.test_secrets import board  # noqa: F401  (node's fixture)
from tests.test_server import make_token
from tests.test_v1 import app_token, ok

WS = "/v1/workspaces/ws_1"


def slash(c, who, text: str, **where):
    name, _, args = text.removeprefix("/").partition(" ")
    return c.post(f"{WS}/commands/{name}:run", json={"args": args, **where}, headers=who)


def card(c, who, post: str) -> tuple[str, dict]:
    """The card's words and its ExtensionAnswer."""
    p = ok(c.get(f"{WS}/posts/{post}", headers=who))["post"]
    return p["blocks"][0]["text"]["markdown"], next(b["extensionAnswer"] for b in p["blocks"] if "extensionAnswer" in b)


def end(c, nodes: dict, job: int, status: str = "done", message: str = "ok") -> None:
    """The node of that job's machine reports it ended."""
    conn = db.connect(nodes["data"] / "board.db")
    try:
        machine = conn.execute("SELECT mc.name FROM requests r JOIN machines mc ON mc.id = r.machine_id "
                               "WHERE r.id = ?", (job,)).fetchone()[0]
    finally:
        conn.close()
    r = c.patch(f"/api/requests/{job}", json={"status": status, "message": message}, headers=nodes[machine])
    assert r.status_code == 200, r.text


def jobs(data, post: str) -> list[int]:
    """The card's jobs, by their machine's name."""
    conn = db.connect(data / "board.db")
    try:
        return [r[0] for r in conn.execute("""SELECT r.id FROM requests r JOIN machines mc ON mc.id = r.machine_id
                                              WHERE r.post_id = ? ORDER BY mc.name DESC""", (int(post[5:]),))]
    finally:
        conn.close()


def setup(gh):  # noqa: F811
    c, data, james = gh["client"], gh["env"]["data"], gh["james"]
    nodes = {"data": data, "studio": node_token(data, "studio"), "nixos": node_token(data, "nixos")}
    assert c.post(f"{WS}/extensions", json={"repo": "rota"}, headers=james).status_code == 201
    return c, james, nodes, f"ch_{channel(data, 'Setup', 'james', 'hi')}"


def test_add_in_a_channel_leaves_a_card_that_says_what_happened(gh):  # noqa: F811
    c, james, nodes, ch = setup(gh)
    r = slash(c, james, "/add rota --nodes studio", channel={"id": ch})
    assert r.status_code == 200, r.text
    assert r.json()["reply"].startswith("Adding **Rota** 0.6.0 on studio.")          # its private reply, as today
    post = r.json()["post"]["id"]
    said, a = card(c, james, post)
    assert (said, a["state"], a["command"], a["text"]) == ("Adding Rota (james): in progress.", "STATE_RUNNING",
                                                            "add", "/add rota --nodes studio")
    (job,) = jobs(nodes["data"], post)
    end(c, nodes, job)
    said, a = card(c, james, post)
    assert (said, a["state"]) == ("Added Rota on studio.", "STATE_DONE")

    # with no channel, today's private reply alone
    r = slash(c, james, "/add rota --nodes studio")
    assert r.status_code == 200 and "post" not in r.json()


def test_failed_on_one_machine_names_which_failed_and_which_worked(gh):  # noqa: F811
    c, james, nodes, ch = setup(gh)
    post = slash(c, james, "/add rota --nodes studio,nixos", channel={"id": ch}).json()["post"]["id"]
    studio, nixos = jobs(nodes["data"], post)
    end(c, nodes, studio)
    assert card(c, james, post)[1]["state"] == "STATE_RUNNING"               # until every machine has ended
    end(c, nodes, nixos, "failed", "no space left on the disk")
    said, a = card(c, james, post)
    assert a["state"] == "STATE_FAILED" and a["error"] == "No space left on the disk."
    assert said == "Adding Rota didn't work on nixos: No space left on the disk. Added Rota on studio."


def test_cancel_stops_what_hasnt_started_and_says_who_has_it(gh):  # noqa: F811
    c, james, nodes, ch = setup(gh)
    post = slash(c, james, "/add rota --nodes studio,nixos", channel={"id": ch}).json()["post"]["id"]
    studio, nixos = jobs(nodes["data"], post)
    assert c.patch(f"/api/requests/{studio}", json={"status": "running"}, headers=nodes["studio"]).status_code == 200

    make_token(nodes["data"], "ana", "member", "human")
    ana = app_token(nodes["data"], "ana", "ana-iphone")
    assert c.post(f"{WS}/commands:cancel", json={"post": {"id": post}}, headers=ana).status_code == 403
    assert c.post(f"{WS}/commands:cancel", json={"post": {"id": post}}, headers=james).status_code == 200
    conn = db.connect(nodes["data"] / "board.db")
    assert conn.execute("SELECT status FROM requests WHERE id = ?", (nixos,)).fetchone()[0] == "cancelled"
    assert conn.execute("SELECT status FROM requests WHERE id = ?", (studio,)).fetchone()[0] == "running"
    conn.close()
    assert card(c, james, post)[1]["state"] == "STATE_RUNNING"               # studio's install finishes first
    end(c, nodes, studio)
    said, a = card(c, james, post)
    assert (a["state"], a["cancelled"]) == ("STATE_FAILED", True)
    assert said == "Adding Rota was cancelled. Added Rota on studio before it was."


def test_remove_and_upgrade_leave_cards_too(gh):  # noqa: F811
    c, james, nodes, ch = setup(gh)
    first = ok(c.get(f"{WS}/posts", headers=james, params={"channel": ch}))["posts"][0]["id"]
    post = slash(c, james, "/remove rota --nodes studio", channel={"id": ch},
                 inThread={"id": first}).json()["post"]["id"]
    (job,) = jobs(nodes["data"], post)
    end(c, nodes, job)
    assert card(c, james, post)[0] == "Removed Rota from studio."
    assert ok(c.get(f"{WS}/posts/{post}", headers=james))["post"]["inThread"]["id"] == first

    post = slash(c, james, "/upgrade rota --nodes studio", channel={"id": ch}).json()["post"]["id"]
    (job,) = jobs(nodes["data"], post)
    end(c, nodes, job)
    assert card(c, james, post)[0] == "Upgraded rota on studio."


def test_a_job_that_ended_before_its_card_is_caught_by_the_clock(gh):  # noqa: F811
    c, james, nodes, ch = setup(gh)
    post = slash(c, james, "/add rota --nodes studio", channel={"id": ch}).json()["post"]["id"]
    (job,) = jobs(nodes["data"], post)
    conn = db.connect(nodes["data"] / "board.db")
    conn.execute("UPDATE requests SET status = 'done' WHERE id = ?", (job,))     # its end, unseen by the card
    conn.commit()
    assert card(c, james, post)[1]["state"] == "STATE_RUNNING"
    job_cards.sweep(conn)
    conn.close()
    assert card(c, james, post)[0] == "Added Rota on studio."


def test_sign_in_leaves_a_card_without_its_link(node):  # noqa: F811
    c, up = node["c"], node["up"]
    app = app_token(node["data"], "james", "iPhone")
    ch = f"ch_{channel(node['data'], 'Sheep', 'james', 'hi')}"
    r = slash(c, app, "/sign-in sheep --nodes studio", channel={"id": ch})
    assert r.status_code == 200, r.text
    url = r.json()["reply"].split(": ", 1)[1]
    assert url.startswith("http://test/oauth/go/")
    post = r.json()["post"]["id"]
    got = ok(c.get(f"{WS}/posts/{post}", headers=app))
    said, a = card(c, app, post)
    assert a["state"] == "STATE_RUNNING" and said.startswith("Signing in to ")
    assert urlparse(url).path.rsplit("/", 1)[1] not in str(got["post"])           # the link stays in the reply
    assert follow_sign_in(up, c, url, app)["state"] == "STATE_DONE"
    said, a = card(c, app, post)
    assert a["state"] == "STATE_DONE" and said.startswith("Signed in to ") and a["signIn"]["id"].startswith("sgn_")
