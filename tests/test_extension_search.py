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
    # nothing fits: no matches, not an error
    text, err = call(c, scene, "find_extensions", need="zzqx")
    assert not err and "claude.ai" not in text and "linear" not in text, text


def test_people_add_extensions_in_the_apps(env):
    c, james, mac, scene, conn, root = setup(env)
    r = c.post(f"{WS}/extensions:find", json={"need": "file bugs"}, headers=james)
    assert r.status_code == 403, r.text
