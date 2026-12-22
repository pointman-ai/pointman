"""The card `/add`, `/remove`, `/upgrade` and `/sign-in` leave where they're run (MB-1190 part 2; loupe, thread 649
[115959]): one post, In progress, then what happened machine by machine. With no channel, the private reply only."""

from urllib.parse import urlparse

from messageboard.server import db, job_cards
from tests.fake_waker import channel, on_node, pending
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


def test_add_cant_be_cancelled_and_its_card_wakes_nobody(gh):  # noqa: F811
    """Where an extension goes is saved before its jobs run, so a cancel wouldn't stop the change (loupe, [116120]).
    The card is the machine's, never the person's: in a DM with an agent it wakes nobody."""
    c, james, nodes, ch = setup(gh)
    on_node(nodes["data"], "editor", "studio")                              # an agent core wakes
    dm = c.post("/api/dms", json={"handle": "editor"}, headers=gh["env"]["james"]).json()["id"]

    def wakes() -> list:
        return [i["id"] for i in pending(nodes["data"]).get("editor", [])]
    r = slash(c, james, "/add rota --nodes studio", channel={"id": f"ch_{dm}"})
    assert r.status_code == 200, r.text
    post = r.json()["post"]["id"]
    assert wakes() == []                                                    # the card woke nobody
    assert c.post(f"{WS}/commands:cancel", json={"post": {"id": post}}, headers=james).status_code == 400
    (job,) = jobs(nodes["data"], post)
    end(c, nodes, job)
    assert card(c, james, post)[0] == "Added Rota on studio."
    assert wakes() == []
    c.post(f"/api/channels/{dm}/messages", json={"body": "cut the intro"}, headers=gh["env"]["james"])
    assert len(wakes()) == 1                                                # as James's own words there do
    # in a channel, the card is the machine's, not James's
    post = slash(c, james, "/add rota --nodes studio", channel={"id": ch}).json()["post"]["id"]
    p = ok(c.get(f"{WS}/posts/{post}", headers=james))
    author = next(m for m in p["linked"]["members"] if m["id"] == p["post"]["author"]["id"])
    assert author["handle"] != "james", author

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
    assert card(c, james, post)[0] == "Upgraded Rota on studio."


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


def _age(data, post: str, seconds: float) -> int:
    """The card made `seconds` earlier, then core's clock: how many cards it ended."""
    conn = db.connect(data / "board.db")
    try:
        with db.transaction(conn):
            conn.execute("UPDATE job_cards SET started_at = started_at - ? WHERE post_id = ?", (seconds, int(post[5:])))
        return job_cards.sweep(conn)
    finally:
        conn.close()


def _status(data, job: int) -> str:
    conn = db.connect(data / "board.db")
    try:
        return conn.execute("SELECT status FROM requests WHERE id = ?", (job,)).fetchone()[0]
    finally:
        conn.close()


def test_a_card_whose_job_no_machine_takes_expires_after_a_day_and_the_job_waits(gh):  # noqa: F811
    """MB-1193 (loupe, thread 649 [116930]): a machine that's off for good leaves its job queued forever, so the card
    expires 24 h after it was made, saying so, and the job stays queued for when the machine is back."""
    c, james, nodes, ch = setup(gh)
    post = slash(c, james, "/add rota --nodes studio,nixos", channel={"id": ch}).json()["post"]["id"]
    studio, nixos = jobs(nodes["data"], post)
    end(c, nodes, studio)
    assert _age(nodes["data"], post, job_cards.UNTAKEN - 60) == 0                    # not yet: it may still come
    assert card(c, james, post)[1]["state"] == "STATE_RUNNING"
    assert _age(nodes["data"], post, 120) == 1
    said, a = card(c, james, post)
    assert (a["state"], a["expired"]) == ("STATE_FAILED", True)
    assert said == ("Adding Rota expired: nixos hasn't picked it up in 24 h. It will still run when nixos is back. "
                    "Added Rota on studio.")
    assert _status(nodes["data"], nixos) == "queued"


def test_a_job_a_machine_has_taken_never_expires_its_card(gh):  # noqa: F811
    c, james, nodes, ch = setup(gh)
    post = slash(c, james, "/add rota --nodes studio", channel={"id": ch}).json()["post"]["id"]
    (job,) = jobs(nodes["data"], post)
    r = c.patch(f"/api/requests/{job}", json={"status": "running"}, headers=nodes["studio"])
    assert r.status_code == 200, r.text
    assert _age(nodes["data"], post, 2 * job_cards.UNTAKEN) == 0
    assert card(c, james, post)[1]["state"] == "STATE_RUNNING"


def test_an_expired_cards_job_that_runs_late_moves_it_to_what_happened(gh):  # noqa: F811
    """The machine comes back and does the job: the same card goes from Expired to Added, and a card of the same
    command run again meanwhile, which reuses the queued job rather than queueing a second, says so too."""
    c, james, nodes, ch = setup(gh)
    post = slash(c, james, "/add rota --nodes studio", channel={"id": ch}).json()["post"]["id"]
    (job,) = jobs(nodes["data"], post)
    assert _age(nodes["data"], post, job_cards.UNTAKEN + 60) == 1
    assert card(c, james, post)[1]["expired"] is True
    again = slash(c, james, "/add rota --nodes studio", channel={"id": ch}).json()["post"]["id"]
    assert jobs(nodes["data"], again) == [job]                                       # the same job, not a second
    end(c, nodes, job)
    for p in (post, again):
        said, a = card(c, james, p)
        assert (said, a["state"], a.get("expired", False)) == ("Added Rota on studio.", "STATE_DONE", False)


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
    assert a["signIn"]["id"].startswith("sgn_")                    # at once: the apps show Cancel from it
    assert urlparse(url).path.rsplit("/", 1)[1] not in str(got["post"])           # the link stays in the reply
    assert follow_sign_in(up, c, url, app)["state"] == "STATE_DONE"
    said, a = card(c, app, post)
    assert a["state"] == "STATE_DONE" and said.startswith("Signed in to ") and a["signIn"]["id"].startswith("sgn_")


def test_a_sign_in_cancelled_from_its_card_stores_nothing(node):  # noqa: F811
    c = node["c"]
    app = app_token(node["data"], "james", "iPhone")
    ch = f"ch_{channel(node['data'], 'Sheep', 'james', 'hi')}"
    r = slash(c, app, "/sign-in sheep --nodes studio", channel={"id": ch})
    url, post = r.json()["reply"].split(": ", 1)[1], r.json()["post"]["id"]
    assert c.post(f"{WS}/commands:cancel", json={"post": {"id": post}}, headers=app).status_code == 200
    said, a = card(c, app, post)
    assert (a["state"], a["cancelled"]) == ("STATE_FAILED", True) and said.endswith("was cancelled.")
    # its link is dead now: a browser coming back is refused, and nothing waits to be stored
    conn = db.connect(node["data"] / "board.db")
    try:
        got = conn.execute("SELECT used_at, error FROM oauth_states WHERE id = ?",
                           (int(a["signIn"]["id"][4:]),)).fetchone()
    finally:
        conn.close()
    assert got["used_at"] is not None and got["error"] == "cancelled by whoever ran it"
    assert "finish-sign-in#" not in c.get(urlparse(url).path, follow_redirects=False).headers.get("location", "")
    assert card(c, app, post)[1]["cancelled"] is True


def test_a_sign_in_that_never_registers_expires(node):  # noqa: F811
    """Its start job ends done, but no sign-in ever comes: the card expires 30 minutes after it was made, as a form's
    card does (loupe, [116296]), rather than staying In progress for good."""
    c = node["c"]
    app = app_token(node["data"], "james", "iPhone")
    ch = f"ch_{channel(node['data'], 'Sheep', 'james', 'hi')}"
    post = slash(c, app, "/sign-in sheep --nodes studio", channel={"id": ch}).json()["post"]["id"]
    conn = db.connect(node["data"] / "board.db")
    try:
        with db.transaction(conn):     # the stand-in node registers at once: here, nothing did
            conn.execute("UPDATE job_cards SET sign_in_id = NULL WHERE post_id = ?", (int(post[5:]),))
            conn.execute("UPDATE requests SET status = 'done' WHERE post_id = ?", (int(post[5:]),))
        job_cards.sweep(conn)
        assert card(c, app, post)[1]["state"] == "STATE_RUNNING"                # not yet: it may still come
        with db.transaction(conn):
            conn.execute("UPDATE job_cards SET started_at = started_at - 1801 WHERE post_id = ?", (int(post[5:]),))
        assert job_cards.sweep(conn) == 1
    finally:
        conn.close()
    said, a = card(c, app, post)
    assert (a["state"], a["expired"]) == ("STATE_FAILED", True) and said.endswith("expired.")
