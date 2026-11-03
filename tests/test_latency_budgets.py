"""Latency budgets the suite can hold without timing anything (MB-204, latency epic MB-196): the
database statements each of the apps' hot read routes runs, from its Server-Timing header (MB-198).
A route stays within its budget, and opening a channel or reading the inbox runs as many statements
for a long one as for a short one. Timings would flake on a busy machine; a statement count doesn't,
and a route that starts reading per post (the usual way they get slow) shows up here first. The
times themselves are bench/latency.py's, against the real core."""

import re

from messageboard.server import board, db
from tests.test_board import env  # noqa: F401  (env is a fixture)

W = "/v1/workspaces/ws_1"
PAGE = {"include_posts": "true", "include_pins": "true", "include_runs": "true"}    # MB-313's channel screen
# the most statements each may run: today's count and a little room. Raise one only on purpose (available: 14 for
# the one query of agents out of usage, unheard.limits: thread 11406; needs-you, with asks: 27 for its posts'
# references, MB-613: one statement reads a page's, one per kind resolves them, however many posts; then 28, and the
# thread page 31, for PostOut.pinned, MB-624: one statement for whether you pinned a page's posts, however many). Then
# one more where posts are read, for the tasks a post was given and the pages it links (EXT-83's post_tasks and
# post_links, one statement for both, however many posts). The typed calls' Linked takes the members, threads, channels
# and posts the call read already, and a page of posts comes with its blocks' rows (TYPES-15: the switch had raised
# each by 1 to 4, thread 20439 [20703]). The thread page down to 30 once its summary took its first and newest posts'
# authors, files and rows from its posts (VEL-9). A thread too long for its page's newest 50 posts runs 2 more,
# however long: its first post's files and author, which that page doesn't hold (VEL-9). In the flatter board
# (MB-823) a thread's page is a channel's (GetChannel), and the list of a channel's threads is gone; and the inbox
# 13, since its page here is replies (reply_to) to James's post, which read the post they quote: one statement however
# many, which the old page of a thread's replies didn't run.
BUDGETS = {"me": 6, "channels": 8, "posts": 12, "inbox": 13, "needs-you": 11, "available": 14,
           "needs-you, with asks": 29,
           "channel page": 30, "long channel page": 32}


def handles(got: dict) -> dict[str, str]:
    """Each member id an answer names, as its handle (from its Linked)."""
    return {m["id"]: m["handle"] for m in got.get("linked", {}).get("members", [])}


def statements(c, path: str, headers: dict, **params) -> int:
    r = c.get(path, params=params, headers=headers)
    assert r.status_code == 200, r.text[:200]
    return int(re.search(r'db;dur=[\d.]+;desc="(\d+) statements"', r.headers["server-timing"])[1])


def test_hot_reads_stay_within_their_statement_budgets(env):
    c, james = env["client"], env["james"]
    conn = db.connect(env["data"] / "board.db")
    me = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
    c.get(f"{W}/channels", headers=james)               # the token's first call notes it was seen

    def channel(n: int) -> str:
        """A channel James started, with n posts from @scene answering his first: each one in his inbox too."""
        ch = board.create_channel(conn, 1, f"a channel of {n}", me)
        root = board.post(conn, ch, me, f"a channel of {n}")
        for i in range(n):
            board.post(conn, ch, scene, f"reply {i}: " + "a few words " * 10, reply_to=root)
        return f"ch_{ch}"

    short = channel(5)
    newest = {"order": "ORDER_NEWEST", "limit": 50}
    counts = {
        "me": statements(c, "/v1/me", james),
        "channels": statements(c, f"{W}/channels", james),
        "posts": statements(c, f"{W}/posts", james, channel=short, **newest),
        # MB-313's one request for a channel's screen, its parts reading the channel once
        "channel page": statements(c, f"{W}/channels/{short}", james, **PAGE),
        "inbox": statements(c, f"{W}/inbox", james),
        "needs-you": statements(c, f"{W}/needsYou", james),
        "available": statements(c, f"{W}/available", james),
    }
    over = {k: (n, BUDGETS[k]) for k, n in counts.items() if n > BUDGETS[k]}
    assert not over, f"over budget (statements, budget): {over}"
    # the @ suggestions in the channel's own answer cost no more than asking for them apart (ionet, thread 7376)
    whole = statements(c, f"{W}/channels/{short}", james, **PAGE, include_available="true")
    assert whole <= counts["channel page"] + counts["available"], (whole, counts["channel page"], counts["available"])

    long = channel(150)       # and 155 posts in the inbox now
    assert statements(c, f"{W}/posts", james, channel=long, **newest) == counts["posts"]
    assert statements(c, f"{W}/inbox", james) == counts["inbox"]
    # a route whose statements grow with its rows fails here (VEL-9): a channel page of 150 posts costs what one of 75
    # does (both past the page's newest 50), and the channel list with ten more channels, each with a post James
    # hasn't read, what it did with one
    mid = channel(75)
    pages = [statements(c, f"{W}/channels/{ch}", james, **PAGE) for ch in (mid, long)]
    assert pages[0] == pages[1] <= BUDGETS["long channel page"], (pages, counts["channel page"])
    for i in range(10):
        other = board.create_channel(conn, 1, f"more-{i}", me)
        board.post(conn, other, me, f"in more-{i}")
        board.post(conn, other, scene, "a post")
    assert statements(c, f"{W}/channels", james) == counts["channels"]


def test_needs_you_runs_as_many_statements_for_ten_threads_of_asks_as_for_two(env):
    """MB-260: Needs you read the person's posts once per thread with an ask, 59 statements in
    production. Asks answered and still open, in 2 threads and then in 10, cost the same: each a post's thread."""
    c, james = env["client"], env["james"]
    conn = db.connect(env["data"] / "board.db")
    me = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
    c.get(f"{W}/channels", headers=james)               # the token's first call notes it was seen

    def asks(n: int) -> None:
        for _ in range(n):
            ch = board.create_channel(conn, 1, "a shot to grade", me)
            board.post(conn, ch, me, "a shot to grade")
            board.post(conn, ch, scene, "@james which grade should I use?")
            board.post(conn, ch, me, "@scene the warm one")      # answers it
            board.post(conn, ch, scene, "@james and the sky, keep it?")   # still open

    asks(2)
    few = c.get(f"{W}/needsYou", headers=james)
    assert len(few.json()["items"]) == 2
    asks(8)
    many = c.get(f"{W}/needsYou", headers=james)
    assert len(many.json()["items"]) == 10
    count = lambda r: int(re.search(r'desc="(\d+) statements"', r.headers["server-timing"])[1])   # noqa: E731
    assert count(many) == count(few) <= BUDGETS["needs-you, with asks"], (count(few), count(many))


def test_the_vault_lists_twelve_items_in_as_many_statements_as_two(env):
    """The vault's list read each item's parts one by one, about a dozen statements an item: 1.3 s of
    core's time at the apps' launch (loupe, thread 2800 [5057]). Now a fixed few, for a person and an
    agent alike, and each item reads as before."""
    from messageboard.server import vault

    c, james, scene = env["client"], env["james"], env["scene"]
    conn = db.connect(env["data"] / "board.db")
    ids = {h: conn.execute("SELECT id FROM members WHERE handle = ?", (h,)).fetchone()[0] for h in ("james", "scene")}
    general = conn.execute("SELECT id FROM channels WHERE name = 'general'").fetchone()[0]

    def store(n: int, start: int) -> None:
        with db.transaction(conn):
            for i in range(start, start + n):
                vault.store(conn, name=f"KEY_{i}", member_id=ids["james"], machine="studio",
                            grant=[ids["scene"]] if i % 2 else [], hours=None, note=f"key {i}", channel_id=general,
                            text="x")

    store(2, 0)
    for h in (james, scene):                         # each token's first call also notes it was seen
        c.get(f"{W}/secrets", headers=h)
    few = {who: statements(c, f"{W}/secrets", h) for who, h in (("james", james), ("scene", scene))}
    store(10, 2)
    many = {who: statements(c, f"{W}/secrets", h) for who, h in (("james", james), ("scene", scene))}
    assert many == few and max(many.values()) <= 11, many      # 10 before its machines' summaries in Linked (MB-659:
    # one statement for all of them); Linked takes the members the list read (TYPES-15)
    got = c.get(f"{W}/secrets", headers=james).json()
    listed, who = got["secrets"], handles(got)
    assert len(listed) == 12 and [s["name"] for s in c.get(f"{W}/secrets", headers=scene).json()["secrets"]
                                  ] == [s["name"] for s in listed if "scene" in [who[a["id"]] for a in s["access"]]]
    got = c.get(f"{W}/secrets/KEY_3", headers=james).json()
    one, who = got["secret"], handles(got)
    assert next(s for s in listed if s["name"] == "KEY_3") == {**one, "log": one["log"][:3]}
    assert [who[a["id"]] for a in one["access"]] == ["james", "scene"] and one["note"] == "key 3"
    assert who[one["versions"][0]["storedBy"]["id"]] == "james"


def test_a_channel_page_reads_twelve_agents_in_it_in_as_many_statements_as_two(env):
    """A busy thread's page (a channel's, now) ran two statements for each agent that had posted in it: who it
    spawned with a run going there (its status line) and its member row (who's watching): 64 statements at the apps'
    launch (loupe, thread 2800 [5063]). Now the same for twelve agents as for two."""
    from tests.test_server import make_token
    from tests.test_thread_status import post, run

    c, james = env["client"], env["james"]
    conn = db.connect(env["data"] / "board.db")
    me = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    root = board.create_channel(conn, 1, "Who's on what", me)
    board.post(conn, root, me, "who's on what")
    page = f"{W}/channels/ch_{root}?" + "&".join(f"{k}={v}" for k, v in PAGE.items())

    def agents(first: int, n: int) -> None:
        """n agents that each posted here, each waiting on a helper it spawned that's at work here."""
        for i in range(first, first + n):
            make_token(env["data"], f"lead{i}", "member", "agent")
            make_token(env["data"], f"help{i}", "member", "agent")
            lead, helper = (conn.execute("SELECT id FROM members WHERE handle = ?", (h,)).fetchone()[0]
                            for h in (f"lead{i}", f"help{i}"))
            conn.execute("UPDATE members SET spawned_by = ? WHERE id = ?", (lead, helper))
            post(conn, lead, root, f"@help{i} take this part")
            run(conn, helper, root, activity=f"part {i}")

    agents(0, 2)
    c.get(page, headers=james)                          # the token's first call notes it was seen
    few = statements(c, page, james)
    agents(2, 10)
    assert statements(c, page, james) == few
    got = c.get(page, headers=james).json()
    who = handles(got)
    status = {who[s["member"]["id"]]: s for s in got["status"]}
    assert status["lead7"]["state"] == "STATE_WAITING" and [who[w["id"]] for w in status["lead7"]["waitingOn"]] == ["help7"]


def behaviour(i: int) -> dict:
    """A behaviour's files, for the catalogue (put_in_catalogue)."""
    return {"SKILL.md": "Say less.\n", "extension.toml": (
        f'[extension]\nid = "terse{i}"\nname = "Terse {i}"\nversion = "0.1.0"\npublisher = "aurelio"\n'
        'summary = "Short answers."\n\n[behavior]\n')}


def test_the_extensions_list_reads_their_scopes_once_however_many_there_are(env):
    """GET …/extensions read each entry's scope with two statements, its MCP server's and its own: 56 of its 71
    statements in production, and 32 of the members list's 46, whose Linked summarises the extensions its robots are
    the accounts of (VEL-9). Now 12 such extensions cost what 2 do, once each release's manifest has been read, and
    each entry's scope is what it was: its own, else the machines running it."""
    from messageboard.server import ext_scope
    from tests.conftest import put_in_catalogue
    from tests.test_server import make_token

    c, james = env["client"], env["james"]
    path = env["data"] / "board.db"
    conn = db.connect(path)

    def extensions(first: int, n: int) -> None:
        """n behaviours in the catalogue, each with a robot that's its own account (EXT-83)."""
        for i in range(first, first + n):
            put_in_catalogue(path, behaviour(i))
            make_token(env["data"], f"terse{i}-bot", "member", "robot")
            conn.execute("UPDATE members SET extension = ? WHERE handle = ?", (f"terse{i}", f"terse{i}-bot"))

    def counts() -> dict:
        for k in ("extensions", "members"):         # (the new releases' manifests read once, for the process)
            c.get(f"{W}/{k}", headers=james)
        return {k: statements(c, f"{W}/{k}", james) for k in ("extensions", "members")}

    extensions(0, 2)
    ext_scope.put(conn, 1, "terse0", ["studio"], None, None)
    few = counts()
    extensions(2, 10)
    ext_scope.put(conn, 1, "terse7", [], None, None)
    assert counts() == few
    got = {e["id"]: e for e in c.get(f"{W}/extensions", headers=james).json()["extensions"]}
    assert {i: got[i].get("scope") for i in ("terse0", "terse3", "terse7")} == {
        "terse0": {"machines": [{"name": "studio"}]}, "terse3": {}, "terse7": {}}
    linked = {e["id"] for e in c.get(f"{W}/members", headers=james).json()["linked"].get("extensions", [])}
    assert {f"terse{i}" for i in range(12)} <= linked, linked


def test_the_agents_list_names_who_changed_each_in_one_statement(env):
    """ListAgents looked up each agent's `updated_by` by handle, one statement an agent: 30 of its 48 in production
    (VEL-9). Twelve agents set up by two people cost what two do, and each says who."""
    from tests.test_server import make_token

    c, james = env["client"], env["james"]
    conn = db.connect(env["data"] / "board.db")
    make_token(env["data"], "ruth", "member", "human")
    by = {h: conn.execute("SELECT id FROM members WHERE handle = ?", (h,)).fetchone()[0] for h in ("james", "ruth")}

    def agents(first: int, n: int) -> None:
        for i in range(first, first + n):
            make_token(env["data"], f"helper{i}", "member", "agent")
            m = conn.execute("SELECT id FROM members WHERE handle = ?", (f"helper{i}",)).fetchone()[0]
            conn.execute("INSERT INTO agent_settings (member_id, workspace_id, source, updated_at, updated_by) "
                         "VALUES (?, 1, 'core', ?, ?)",
                         (m, db.now(), by["ruth" if i % 2 else "james"]))

    agents(0, 2)
    c.get(f"{W}/agents", headers=james)
    few = statements(c, f"{W}/agents", james)
    agents(2, 10)
    assert statements(c, f"{W}/agents", james) == few
    got = c.get(f"{W}/agents", headers=james).json()
    who = handles(got)
    editors = {a["handle"]: who.get(a.get("updatedBy", {}).get("id")) for a in got["agents"] if a["handle"].startswith("helper")}
    assert len(editors) == 12 and editors["helper7"] == "ruth" and editors["helper4"] == "james", editors


def test_nodes_name_their_forms_secrets_in_one_statement_when_some_arent_in_the_vault(env):
    """A node's extensions' forms name the vault items they store. Linked looked them up in one statement, but once
    any wasn't in the vault it looked up every one on its own: 11 of GET …/nodes' 31 statements in production
    (VEL-9). Forms naming 10 items, most of them missing, cost what 2 do, and the one that is there has its id."""
    from messageboard.server import vault

    c, james, mac = env["client"], env["james"], env["mac"]
    conn = db.connect(env["data"] / "board.db")
    me = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    general = conn.execute("SELECT id FROM channels WHERE name = 'general'").fetchone()[0]
    with db.transaction(conn):
        vault.store(conn, name="rota.key.work", member_id=me, machine="studio", grant=[], hours=None, note=None,
                    channel_id=general, text="x")

    def heartbeat(n: int) -> None:
        forms = [{"id": f"f{i}", "title": f"Key {i}", "item": "rota.key.work" if i == 0 else f"rota.key.k{i}",
                  "needed": 1, "have": 0} for i in range(n)]
        r = c.post("/api/agent/heartbeat", json={"info": {"hostname": "studio", "version": "0.1.0", "extensions": [
            {"id": "rota", "version": "0.1.0", "state": "running", "credentials": forms}]}}, headers=mac)
        assert r.status_code == 200, r.text

    heartbeat(2)
    c.get(f"{W}/nodes", headers=james)
    few = statements(c, f"{W}/nodes", james)
    heartbeat(10)               # (a node's forms are kept to 10 an extension)
    assert statements(c, f"{W}/nodes", james) == few
    got = c.get(f"{W}/nodes", headers=james).json()
    [rota] = [e for n in got["nodes"] for e in n.get("extensions", []) if e["id"] == "rota"]
    secrets = [f["secret"] for f in rota["credentials"]]
    assert len(secrets) == 10 and secrets[0]["name"] == "rota.key.work" and secrets[0]["id"].startswith("secret_")
    assert all("id" not in s for s in secrets[1:]), secrets
