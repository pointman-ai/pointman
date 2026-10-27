"""Links on file cards (server/design.py): a file shared with an https link has a button for it on its
card, and revisions are versions of one card. Claude Design was dropped for Open Design (649 [2034]),
so no member is marked as one that can make designs."""

import re

import pytest

from messageboard.server import db, design
from tests.test_board import call, channel_id, env  # noqa: F401  (env is a fixture)
from tests.test_server import publish, upload
from tests.test_v1 import app_token

PNG = b"\x89PNG\r\n\x1a\n" + b"design" * 20


def test_links_are_https_and_labelled():
    assert design.link("https://claude.ai/design/p/0f3c") == {"url": "https://claude.ai/design/p/0f3c",
                                                              "label": "Open in Claude"}
    assert design.link("https://www.figma.com/file/x")["label"] == "Open in Figma"
    assert design.link("https://example.com/x")["label"] == "Open link"
    assert design.link(None) is None and design.link("") is None
    for bad in ("http://claude.ai/x", "javascript:alert(1)", "https://", "https://claude.ai/a b",
                "https://claude.ai/" + "x" * 3000, "file:///etc/passwd"):
        with pytest.raises(design.LinkError):
            design.link(bad)


def test_a_design_shared_with_its_link_opens_in_claude(env):  # noqa: F811
    c, scene, mac, james = env["client"], env["scene"], env["mac"], env["james"]
    general = channel_id(c, james, "general")
    tid = c.post(f"/api/channels/{general}/messages", json={"body": "Settings, redesigned?", "title": "Settings"},
                 headers=james).json()["id"]

    def share(link):
        text, err = call(c, scene, "share_file", path="designs/settings.png", thread=f"thr_{tid}", text="v1",
                         link=link, wait="0")
        assert not err, text
        return c.get("/api/requests", headers=james).json()[0]

    req = share("https://claude.ai/design/p/0f3c")
    assert req["params"]["link"] == {"url": "https://claude.ai/design/p/0f3c", "label": "Open in Claude"}
    text, err = call(c, scene, "share_file", path="designs/settings.png", thread=f"thr_{tid}", link="http://x.y/z",
                     wait="0")
    assert err and "https://" in text, text

    # the Mac publishes it for that request: the link goes on the version
    sha = upload(c, mac, PNG, "image/png")
    out = publish(c, mac, "designs/settings.png", [{"role": "image", "sha256": sha, "name": "settings.png",
                                                    "mime": "image/png"}], post={"request_id": req["id"]})
    a = c.get(f"/api/assets/{out['asset_id']}", headers=james).json()
    assert a["versions"][0]["meta"]["link"]["label"] == "Open in Claude"
    r = c.get(f"/v1/workspaces/ws_1/files/file_{out['asset_id']}", headers=app_token(env["data"], "james", "x"))
    assert r.status_code == 200, r.text
    assert r.json()["file"]["latest"]["link"] == {"url": "https://claude.ai/design/p/0f3c", "label": "Open in Claude"}
    text, _ = call(c, scene, "get_file", file=out["asset_id"])
    latest = re.search(r"^latest:\n((?:  .*\n)*)", text, re.M)   # the newest version's link and label
    assert latest and "link:\n    url: https://claude.ai/design/p/0f3c\n    label: Open in Claude\n" in latest[1], text

    # a revision at the same path: v2 of the same card, with its own link
    req2 = share("https://claude.ai/design/p/0f3c?rev=2")
    sha2 = upload(c, mac, PNG + b"v2", "image/png")
    out2 = publish(c, mac, "designs/settings.png", [{"role": "image", "sha256": sha2, "name": "settings.png",
                                                     "mime": "image/png"}], post={"request_id": req2["id"]})
    assert out2["asset_id"] == out["asset_id"] and out2["number"] == 2
    versions = c.get(f"/api/assets/{out['asset_id']}", headers=james).json()["versions"]
    assert [v["meta"].get("link", {}).get("url") for v in versions] == [
        "https://claude.ai/design/p/0f3c?rev=2", "https://claude.ai/design/p/0f3c"]


def test_no_one_is_marked_as_making_designs(env):  # noqa: F811
    c, scene, james = env["client"], env["scene"], env["james"]
    conn = db.connect(env["data"] / "board.db")
    try:
        editor = conn.execute("SELECT id FROM members WHERE handle = 'editor'").fetchone()["id"]
        conn.execute("""INSERT INTO agent_settings (member_id, workspace_id, client, resident, source, updated_at)
                        VALUES (?, 1, 'claude', 1, 'core', ?)""", (editor, db.now()))
    finally:
        conn.close()
    # a resident Claude Code agent was Claude Design's "can make designs"; with Open Design any agent can
    members = {m["handle"]: m for m in c.get("/api/members", headers=james).json()}
    assert "designs" not in members["editor"]
    assert "designs" not in c.get("/api/members/editor/profile", headers=james).json()["member"]
    r = c.get("/v1/workspaces/ws_1/members", headers=app_token(env["data"], "james", "x"))
    assert r.status_code == 200, r.text
    typed = {m["handle"]: m for m in r.json()["members"]}
    assert "editor" in typed and "design" not in str(typed["editor"]).lower()
    text, _ = call(c, scene, "list_available")
    assert "member: @editor (mem_" in text and "designs" not in text
