"""The block examples in create_post's description (CreatePostRequest.blocks' comment in posts_service.proto, TYPES-12):
each one, as written there, is a block create_post takes, and the post keeps it."""

import json
import re

from messageboard.typed.doors import descriptors, doors
from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_typed_mcp import call, line


def examples() -> list[dict]:
    """The blocks' description's examples: each `{…}` in backticks, as JSON."""
    door = next(m for s in doors(descriptors())["services"] for m in s["methods"] if m["mcp"] == "create_post")
    doc = next(f["doc"] for f in door["fields"] if f["name"] == "blocks")
    return [json.loads(x) for x in re.findall(r"`(\{.*?\})`", doc)]


def test_create_post_takes_each_block_its_description_shows(env):  # noqa: F811
    c, scene = env["client"], env["scene"]
    shown = examples()
    families = [next(iter(b)) for b in shown]
    assert families == ["text", "chart", "chart", "chart", "list", "code", "ask"], families   # heading, table, stat…
    text, err = call(c, scene, "create_thread", channel="#general", title="Release 18", blocks=["Release 18 is out."])
    assert not err, text
    thread = line(text, "id")
    for block in shown:
        text, err = call(c, scene, "create_post", thread=thread, blocks=["What it shows.", block])
        assert not err, (block, text)
        post = line(text, "id")
        got = c.get(f"/next/v1/workspaces/ws_1/posts/{post}", headers=scene).json()["post"]["blocks"]
        assert len(got) == 2 and next(iter(set(got[1]) - {"id"})) == next(iter(block)), (block, got)
