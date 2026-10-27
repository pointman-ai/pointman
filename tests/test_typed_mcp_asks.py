"""An agent's asks, its own profile and its secrets as MCP tools at /mcp (TYPES-7, TYPES-12): update_me,
generate_avatar, revoke_secret, ask_secret, ask_mcp_server and create_permission, each answering as text
(typed/text.py) and refusing what the hand-written tool before it refused."""

from messageboard.server import db
from tests.test_avatars import openai  # noqa: F401  (a fixture: OpenAI's image API, a stand-in)
from tests.test_board import channel_id, env  # noqa: F401  (a fixture)
from tests.test_mcp_access import linear
from tests.test_typed_mcp import call, line
from tests.test_typed_secrets import access, machines, stored


def thread(env) -> int:
    c, james = env["client"], env["james"]
    db.connect(env["data"] / "board.db").execute("WITH mc AS (INSERT INTO machines (name, created_at) VALUES ('studio', 0) ON CONFLICT (name) DO UPDATE SET name = excluded.name RETURNING id) UPDATE members SET wake_machine_id = (SELECT id FROM mc) WHERE handle = 'scene'")
    return c.post(f"/api/channels/{channel_id(c, james, 'general')}/threads",
                  json={"title": "Loft", "body": "@scene relight the loft"}, headers=james).json()["id"]


def test_an_agent_names_describes_and_draws_itself(env, openai):  # noqa: F811
    c, scene = env["client"], env["scene"]
    text, err = call(c, scene, "update_me", handle="loft-lighting", description="Lights the loft in Blender")
    assert not err, text
    assert line(text, "handle") == "loft-lighting" and line(text, "description") == "Lights the loft in Blender"
    text, err = call(c, scene, "update_me", handle="lights")
    assert err and "once a day" in text
    text, err = call(c, scene, "generate_avatar", description="a cheerful robot set designer, teal and orange")
    assert not err and line(text, "url").startswith("/media/"), text
    assert len(openai) == 1


def test_an_agent_asks_for_a_secret_and_gives_up_its_access(env):  # noqa: F811
    c, scene = env["client"], env["scene"]
    machines(env)
    root = thread(env)
    text, err = call(c, scene, "ask_secret", secret="GRAFANA_API_KEY", why="to read the dashboards", thread=root)
    assert not err and line(text, "post").startswith("post_"), text
    stored(env, "DEER_API_KEY", access=["scene", "editor"])
    text, err = call(c, scene, "revoke_secret", secret="DEER_API_KEY")
    assert err and "only @james (who stored it)" in text
    text, err = call(c, scene, "revoke_secret", secret="DEER_API_KEY", member="@editor")
    assert not err, text
    text, err = call(c, scene, "revoke_secret", secret="DEER_API_KEY", member="scene")
    assert not err and access(env, "DEER_API_KEY") == ["james"], text


def test_an_agent_asks_for_a_server_and_a_rule(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    root = thread(env)
    linear(c, james)
    text, err = call(c, scene, "ask_mcp_server", server="linear", why="to file the bugs", thread=root)
    assert not err and line(text, "server") == "linear", text
    text, err = call(c, scene, "create_permission", rule="Bash(gh pr view:*)", why="to read the PR", thread=root)
    assert not err and line(text, "rule") == "Bash(gh pr view:*)" and line(text, "post").startswith("post_"), text
    text, err = call(c, scene, "create_permission", rule="Bash(ffmpeg)", why="to cut", thread=root)
    assert err and "Bash(ffmpeg:*)" in text
