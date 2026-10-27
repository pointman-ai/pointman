"""A workspace's agents add, install and remove extensions as its nodes do (James, thread 649 [17696], MB-586):
`install_extension` and `uninstall_extension` do what `/add` and `/remove` do, each change is audited with the agent,
and its extension.updated event says who. Bringing a repo into the catalogue, and MCP servers, stay a person's."""

import re

from messageboard.server import db
from tests.test_board import call, env  # noqa: F401  (env is a fixture)
from tests.test_extension_releases import catalogue, gh, other_workspace  # noqa: F401  (gh is a fixture)
from tests.test_node_adds_extensions import audited, node_token, stream_on  # noqa: F401
from tests.test_server import make_token
from tests.test_typed_mcp import line
from tests.test_v1 import machine_ref as machine

WS = "/v1/workspaces/ws_1"


def slash(c, headers, text):
    """A slash command as typed (RunCommand): its name, and the rest of the line."""
    name, _, args = text.removeprefix("/").partition(" ")
    return c.post(f"{WS}/commands/{name}:run", json={"args": args}, headers=headers)


def changes(data, extension: str) -> list[tuple]:
    conn = db.connect(data / "board.db")
    try:
        return [tuple(r) for r in conn.execute(
            """SELECT x.change, m.handle FROM extension_changes x LEFT JOIN members m ON m.id = x.by_member
               WHERE x.extension = ? ORDER BY x.id""", (extension,))]
    finally:
        conn.close()


def test_an_agent_adds_and_removes_an_extension_in_the_slash_commands_words(gh):  # noqa: F811
    c, board, data, james = gh["client"], gh["env"], gh["env"]["data"], gh["james"]
    scene = board["scene"]
    node_token(data, "studio")
    studio = machine(gh["env"], "studio")           # as core has heard of it (TYPES-19), so a request can name it
    said_studio = f"studio ({studio['id']})"        # a Ref in a tool's words: its name, its id beside it
    cursor = c.get(f"{WS}/events", headers=james).json()["next"]["id"]
    assert c.post(f"{WS}/extensions", json={"repo": "rota"}, headers=james).status_code == 201

    text, err = call(c, scene, "install_extension", extension="rota", nodes=["studio"])
    assert not err and line(text, "machines") == said_studio and f"- machine: {said_studio}" in text, text
    job = line(text, "job")
    said = slash(c, scene, "/add rota --nodes studio")
    assert said.status_code == 200
    assert said.json()["reply"] == f"Adding **Rota** 0.6.0 on studio.\n- studio: installing ({job})"
    text, err = call(c, scene, "install_extension", extension="rota")
    assert not err and line(text, "all") == "true", text
    said = slash(c, scene, "/add rota").json()["reply"]
    assert said.startswith("Adding **Rota** 0.6.0 on every node, and on any that joins later."), said

    text, err = call(c, scene, "uninstall_extension", extension="rota", nodes=["studio"])
    assert not err and f"- machine: {said_studio}" in text and re.fullmatch(r"job_\d+", line(text, "job")), text
    assert slash(c, scene, "/remove rota --nodes studio").json()["reply"].startswith("Removing **rota** from studio.")
    text, err = call(c, scene, "uninstall_extension", extension="rota")
    assert not err and line(text, "extension") == "rota" and "all:" not in text and "machines:" not in text, text

    # audited with the agent, and the event says who
    assert set(audited(data, "extension.install")) == {"scene"}
    assert set(audited(data, "extension.remove")) == {"scene"}
    assert changes(data, "rota")[-1] == ("uninstalled", "scene") and ("installed", "scene") in changes(data, "rota")
    page = c.get(f"{WS}/events", params={"after": cursor}, headers=james).json()
    ids = {m["handle"]: m["id"] for m in page.get("linked", {}).get("members", [])}
    assert {"extension": {"id": "rota"}, "change": "CHANGE_INSTALLED", "by": {"id": ids["scene"], "name": "scene"}} in [
        e["extensionUpdated"] for e in page.get("events", []) if "extensionUpdated" in e]
    # and a catalogue it can't change
    assert c.delete(f"{WS}/extensions/rota", headers=scene).status_code == 403
    assert "rota" in catalogue(c, james)


def test_an_agent_cant_bring_a_repo_in_or_set_up_an_mcp_server(gh):  # noqa: F811
    c, board, james = gh["client"], gh["env"], gh["james"]
    scene = board["scene"]
    text, err = call(c, scene, "install_extension", extension="rota")
    assert err and "isn't in the workspace's catalogue" in text and "a person's" in text, text
    text, err = call(c, scene, "install_extension", extension="pointman-ai/mb-rota")
    assert err and "extension.id: does not match" in text, text
    r = slash(c, scene, "/add rota")
    assert r.status_code == 403 and "ask an owner or admin" in r.json()["error"]["message"]
    r = c.post(f"{WS}/extensions", json={"repo": "rota"}, headers=scene)
    assert r.status_code == 403 and "people and nodes" in r.json()["error"]["message"]     # CreateExtension's callers
    r = slash(c, scene, "/add linear --url https://mcp.linear.app/mcp")
    assert r.status_code == 403 and "ask_mcp_server" in r.json()["error"]["message"]
    assert "rota" not in catalogue(c, james)
    # a name that's an option is refused before anything runs
    text, err = call(c, scene, "install_extension", extension="--url")
    assert err and "extension.id: does not match" in text, text


def test_a_guest_agent_is_refused_and_another_workspaces_agent_finds_nothing(gh):  # noqa: F811
    c, board, data, james = gh["client"], gh["env"], gh["env"]["data"], gh["james"]
    assert c.post(f"{WS}/extensions", json={"repo": "rota"}, headers=james).status_code == 201
    conn = db.connect(data / "board.db")
    try:
        conn.execute("UPDATE workspace_members SET role = 'guest' WHERE member_id = "
                     "(SELECT id FROM members WHERE handle = 'scene')")
    finally:
        conn.close()
    for path in ("install", "uninstall"):
        assert c.post(f"{WS}/extensions/rota:{path}", json={}, headers=board["scene"]).status_code == 403
    assert c.post(f"{WS}/extensions", json={"repo": "rota"}, headers=board["scene"]).status_code == 403
    text, err = call(c, board["scene"], "install_extension", extension="rota")
    assert err, text

    other_workspace(data)
    acme = make_token(data, "acmebot", "member", "agent")
    conn = db.connect(data / "board.db")
    try:
        conn.execute("DELETE FROM workspace_members WHERE member_id = (SELECT id FROM members WHERE handle = 'acmebot')")
        conn.execute("INSERT INTO workspace_members VALUES (2, (SELECT id FROM members WHERE handle = 'acmebot'), "
                     "'member', 0)")
    finally:
        conn.close()
    for path in ("install", "uninstall"):
        assert c.post(f"{WS}/extensions/rota:{path}", json={}, headers=acme).status_code == 404
    # CreateExtension is never an agent's: the same 403 as for a workspace that isn't there, so it tells nothing
    r = c.post(f"{WS}/extensions", json={"repo": "rota"}, headers=acme)
    assert r.status_code == 403 and r.json() == c.post("/v1/workspaces/ws_99/extensions", json={"repo": "rota"},
                                                       headers=acme).json(), r.text
    assert "rota" in catalogue(c, james)
