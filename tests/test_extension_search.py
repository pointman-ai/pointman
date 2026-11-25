"""An agent finds a tool for a need in words: what it has, the catalogue, the workspace's MCP servers and the person's
claude.ai connectors, best first, each with the call that adds it (find_extensions; extension_search.py, EXT-173)."""

from messageboard.server.extension_search import Candidate, rank, words
from tests.test_board import call, env  # noqa: F401  (env is a fixture)
from tests.test_mcp_access import WS, linear, setup


def cand(name, source="catalogue", summary="", tools=""):
    return Candidate(name, summary, source, "none", "verified", name, "",
                     {"name": words(name), "summary": words(summary), "tools": words(tools)})


def test_words_drop_stop_words_and_rank_puts_names_first_then_what_you_have():
    assert words("Read my Notion pages, please") == ["read", "notion", "pages"]
    got = rank("transcribe a video", [
        cand("ElevenLabs", summary="Speech to text and transcripts", tools="elevenlabs.stt"),
        cand("Resolve", summary="Edit video timelines in DaVinci Resolve"),
        cand("Video", source="connected"), cand("Video"), cand("Oura", summary="Sleep and readiness")])
    # a name beats a summary; of two names alike, the one you have comes first; nothing that doesn't fit at all
    assert [(c.name, c.source) for c in got] == [("Video", "connected"), ("Video", "catalogue"),
                                                 ("ElevenLabs", "catalogue"), ("Resolve", "catalogue")]
    assert rank("x", [cand("Oura")]) == [] and len(rank("video", [cand(f"Video {i}") for i in range(9)])) == 5


def test_an_agent_finds_a_server_and_a_connector_and_is_told_the_call_that_adds_each(env):
    c, james, mac, scene, conn, root = setup(env)
    linear(c, james)
    c.post("/v1/node/health", json={"machine": "studio", "parts": [
        {"id": "mcp/claude.ai Notion", "kind": "mcp", "state": "ok"},
        {"id": "mcp/claude.ai Gmail", "kind": "mcp", "state": "ok"}]}, headers=mac)
    text, err = call(c, scene, "find_extensions", need="file the bugs in Linear")
    assert not err, text
    # the workspace's linear, alone (a catalogue extension with "file" in a tool's description fits too little)
    assert text.startswith("name: linear\nsummary: The workspace's linear MCP server\nsource: workspace_mcp\n"), text
    assert 'next: ask_mcp_server(server="linear", why=…, thread=…)' in text and "\n\nname:" not in text, text
    text, err = call(c, scene, "find_extensions", need="read my Notion pages")
    assert not err and "claude.ai Notion" in text and "Gmail" not in text, text
    # a connector's common uses count: mail finds Gmail
    text, err = call(c, scene, "find_extensions", need="check my email inbox")
    assert not err and text.startswith("name: claude.ai Gmail\n") and "auth: oauth" in text, text
    assert "source: claude_connector" in text and 'ask_mcp_server(server="claude.ai Gmail"' in text, text
    # once granted, it's yours: connected, and the answer says so rather than how to ask
    r = c.post(f"{WS}/agents/scene/extensions:grant", json={"name": "linear"}, headers=james)
    assert r.status_code == 200, r.text
    text, err = call(c, scene, "find_extensions", need="linear issues")
    assert not err and "source: connected" in text and "you have it" in text and "ask_mcp_server" not in text, text
    assert 'call_tool(server="linear"' in text, text      # through the gateway at once (EXT-174)
    # nothing fits: no matches, not an error
    text, err = call(c, scene, "find_extensions", need="zzqx")
    assert not err and "claude.ai" not in text and "linear" not in text, text


def test_people_add_extensions_in_the_apps(env):
    c, james, mac, scene, conn, root = setup(env)
    r = c.post(f"{WS}/extensions:find", json={"need": "file bugs"}, headers=james)
    assert r.status_code == 403, r.text


def test_an_agent_asks_for_a_catalogue_extension_with_one_card_and_installs_it_once_added(env):
    """EXT-173's card: find_extensions points a catalogue extension a person signs in to at ask_mcp_server, whose
    card says "Add <name>" to what it's for; added, the agent installs it (nothing is granted behind it)."""
    from messageboard.server import board, db, mcp_access
    from tests.test_extension_credentials import manifest
    from tests.test_mcp_access import answer, audited

    c, james, mac, scene, conn, root = setup(env)
    agent = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
    catalogue = {"accounts": (manifest(), {})}
    with db.transaction(conn):
        mid = mcp_access.request(conn, agent, "accounts", "Read my Claude accounts", root, catalogue)
    m = board.message(conn, mid)
    meta = db.loads(m["meta"], {})
    assert m["body"].startswith("@james Add **") and " to read my Claude accounts?" in m["body"], m["body"]
    assert "I install it on studio, and you sign in to it there (`/accounts add`)." in m["body"], m["body"]
    assert meta["decision"]["options"][1] == "Not now" and meta["decision"]["options"][0].startswith("Add ")
    assert meta["access"] == {"agent": agent, "server": "accounts", "extension": True, "machine": "studio"}
    # the apps offer "Sign in to accounts" on studio once it's added (Ask.Choice.sign_in)
    from messageboard.server.v1.conversations import decision_out
    from messageboard.typed.blockrows import decision_ask
    choice = decision_ask(decision_out(m), {}).choice
    assert (choice.sign_in.extension.id, choice.sign_in.machine.name) == ("accounts", "studio"), choice
    answer(c, james, mid, 1)
    got = [e for e in audited(c, james) if e["action"] == "agent.extension_allowed"]
    assert len(got) == 1 and "accounts" in str(got[0]), got
    # one that needs no sign-in, or a behaviour, isn't the card's: the agent installs it, or an owner gives it
    with db.transaction(conn):
        for ext in ("blender", "spacesheep"):
            try:
                mcp_access.request(conn, agent, ext, "x", root, {ext: (manifest(""), {})})
                raise AssertionError(ext)
            except board.BoardError as e:
                assert "has no MCP server called" in str(e), e


def test_a_tool_its_person_declined_isnt_offered_again_for_30_days_unless_they_ask(env):
    """EXT-176: "Not now" on an agent's card is remembered for whoever tapped it; find_extensions ranks that tool last
    and says when to ask again, and an Add is kept too."""
    import time

    from messageboard.server import extension_search
    from tests.test_mcp_access import answer

    c, james, mac, scene, conn, root = setup(env)
    linear(c, james)
    text, err = call(c, scene, "ask_mcp_server", server="linear", why="to file the bugs", thread=root)
    assert not err, text
    ask = c.get(f"/api/threads/{root}", headers=james).json()["posts"][-1]
    answer(c, james, ask["id"], 2)                                 # Not now
    text, err = call(c, scene, "find_extensions", need="file the bugs in Linear")
    assert not err and "name: linear" in text and "@james said Not now on" in text, text
    assert "unless they ask for it; then ask_mcp_server" in text, text
    agent = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
    assert set(extension_search.held_back(conn, agent)) == {"linear"}
    assert extension_search.held_back(conn, agent, now=time.time() + 31 * 86400) == {}, "it's offered again after 30 days"
    # asked again and added: the newest answer is what's kept
    text, err = call(c, scene, "ask_mcp_server", server="linear", why="James asked me to file them", thread=root)
    assert not err, text
    ask = c.get(f"/api/threads/{root}", headers=james).json()["posts"][-1]
    answer(c, james, ask["id"], 1)
    assert extension_search.held_back(conn, agent) == {}
    got = conn.execute("SELECT choice FROM tool_choices WHERE ref = 'linear'").fetchone()
    assert got["choice"] == "added"


REGISTRY = [
    {"server": {"name": "com.notion/notion", "title": "Notion", "description": "Read and write Notion pages",
                "remotes": [{"type": "streamable-http", "url": "https://mcp.notion.com/mcp"}]}},
    {"server": {"name": "io.github.someone/notion-tools", "description": "Notion pages, unofficial",
                "remotes": [{"type": "streamable-http", "url": "https://notion-tools.example.dev/mcp"}]}},
    {"server": {"name": "com.foreverworks/notion", "description": "Notion pages as Markdown",
                "packages": [{"registryType": "npm", "identifier": "@foreverworks/mcp-notion"}]}},
]


def test_a_registry_server_matches_most_of_the_need():
    """EXT-177, the live check of 25 Nov (thread 649 [77034]): the registry is searched a word at a time, so a need found
    servers that share one word with it, verified ones added with no tap. The agent's own tools may match on less."""
    from messageboard.server.extension_search import Candidate, rank, words

    def at(name: str, summary: str, source: str = "registry") -> Candidate:
        return Candidate(name, summary, source, "none", "verified", name, "", {"name": words(name), "summary": words(summary)})

    found = [at("Cash Page", "Take payments on a page"), at("Page Fetch", "Fetch a web page"),
             at("Page Designer", "Design a landing page"), at("Open Design", "Designs screens", "connected")]
    assert [c.name for c in rank("design a page", found)] == ["Open Design", "Page Designer"]
    found = [at("Learn the Dao", "Learn a chapter a day"), at("Microsoft Ads", "Search campaigns"),
             at("Microsoft Learn", "Search Microsoft's docs")]
    assert [c.name for c in rank("search Microsoft Learn docs", found)] == ["Microsoft Learn"]
    assert [c.name for c in rank("notion", [at("Notion", "Pages")])] == ["Notion"]


def test_a_reason_midway_in_a_sentence_keeps_a_words_own_capitals():
    from messageboard.server.mcp_access import midway
    assert [midway(r) for r in ("Read my pages", "EXT-173 live test", "GitHub's issues", "x")] == \
        ["read my pages", "EXT-173 live test", "GitHub's issues", "x"]


def test_the_public_registry_verified_ones_are_added_at_once_and_others_wait_for_an_owner(env, monkeypatch):
    """EXT-177 with James's C (thread 73687 [73734]): find_extensions has the registry's servers after the workspace's;
    a verified one (its maker runs it) joins at once, said in the thread; a community one is an owner's card."""
    from messageboard.server import mcp_registry, mcp_servers
    from tests.test_mcp_access import answer

    monkeypatch.setattr(mcp_registry, "servers", lambda q: [e for e in REGISTRY if q.lower() in str(e).lower()])
    monkeypatch.setattr(mcp_registry, "signs_in", lambda url: "notion.com" in url)
    c, james, mac, scene, conn, root = setup(env)
    text, err = call(c, scene, "find_extensions", need="read my Notion pages")
    assert not err and "source: registry" in text, text
    blocks = {b.split("\nref: ")[1].split("\n")[0]: b for b in text.split("\n\n") if "\nref: " in b}
    assert "trust: verified" in blocks["com.notion/notion"] and "added at once" in blocks["com.notion/notion"], text
    assert "trust: community" in blocks["io.github.someone/notion-tools"], text
    assert "an owner adds it" in blocks["com.foreverworks/notion"], text

    # verified: added with no tap, said in the thread, signing in with OAuth as its endpoint asks
    text, err = call(c, scene, "ask_mcp_server", server="com.notion/notion", why="Read my Notion pages", thread=root)
    assert not err, text
    said = c.get(f"/api/threads/{root}", headers=james).json()["posts"][-1]
    assert said["body"].startswith("Added **Notion** from the public MCP registry") and "decision" not in said["meta"]
    s = mcp_servers.get(conn, 1, "notion")
    assert (s["url"], s["auth"], s["agents"]) == ("https://mcp.notion.com/mcp", "oauth", ["scene"]), s

    # community: a card for the owners; Add makes it the workspace's and the agent's
    text, err = call(c, scene, "ask_mcp_server", server="io.github.someone/notion-tools", why="Read pages", thread=root)
    assert not err, text
    card = c.get(f"/api/threads/{root}", headers=james).json()["posts"][-1]
    assert card["meta"]["decision"]["options"][0] == "Add notion-tools" and "community server" in card["body"], card
    answer(c, james, card["id"], 1)
    s = mcp_servers.get(conn, 1, "notion-tools")
    assert (s["auth"], s["agents"]) == ("none", ["scene"]), s

    # a package-only one runs on a machine: not the agent's to add
    text, err = call(c, scene, "ask_mcp_server", server="com.foreverworks/notion", why="x", thread=root)
    assert err and "runs as a package on a machine" in text, text


def test_a_server_found_on_the_web_is_always_an_owners_card(env):
    """EXT-177: an https URL an agent found is `unknown`, so an owner adds it whatever it is; never a local address."""
    from messageboard.server import mcp_servers
    from tests.test_mcp_access import answer

    c, james, mac, scene, conn, root = setup(env)
    text, err = call(c, scene, "ask_mcp_server", server="https://mcp.tickets.example/mcp", why="File tickets", thread=root)
    assert not err, text
    card = c.get(f"/api/threads/{root}", headers=james).json()["posts"][-1]
    assert card["meta"]["decision"]["options"][0] == "Add mcp.tickets.example" and "nobody has checked" in card["body"]
    answer(c, james, card["id"], 1)
    s = mcp_servers.get(conn, 1, "tickets")
    assert (s["url"], s["agents"]) == ("https://mcp.tickets.example/mcp", ["scene"]), s
    text, err = call(c, scene, "ask_mcp_server", server="https://localhost/mcp", why="x", thread=root)
    assert err and "on the internet" in text, text
