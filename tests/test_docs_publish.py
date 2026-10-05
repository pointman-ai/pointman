"""The developer docs as pages, published through the Spacesheep integration (server/docs.py,
agent/docs_publish.py): a push to main that changes docs/dev queues a publish; a node builds the docs
at that commit and redeploys only what changed; core lists each doc with its page."""

import hashlib
import hmac
import json
import shutil
import subprocess
from pathlib import Path

import httpx
import pytest

from messageboard.agent.docs_publish import DocsError, DocsPublisher
from messageboard.server import db, docs
from tests.test_board import channel_id, env  # noqa: F401  (env is a fixture)
from tests.test_v1 import app_token

ROOT = Path(__file__).resolve().parents[1]
SHA = "c" * 40


def push(ref="refs/heads/main", repo="jamescalam/message-board", paths=("docs/dev/extensions.md",), after=SHA):
    return {"ref": ref, "after": after, "repository": {"full_name": repo, "default_branch": "main"},
            "commits": [{"id": after, "modified": list(paths)}]}


def test_a_push_to_main_that_changes_the_docs_queues_one_publish(env):  # noqa: F811
    conn = db.connect(env["data"] / "board.db")
    try:
        assert docs.on_push(conn, push(ref="refs/heads/patchbay/x")) is None
        assert docs.on_push(conn, push(paths=("src/messageboard/server/app.py",))) is None
        assert docs.on_push(conn, push(repo="someone/else")) is None
        rid = docs.on_push(conn, push())
        req = conn.execute("SELECT * FROM requests WHERE id = ?", (rid,)).fetchone()
        params = db.loads(req["params"])
        assert req["kind"] == "docs.publish" and req["created_by"] == "github"
        assert params == {"repo": "jamescalam/message-board", "commit": SHA, "person": "james", "pages": {}}
        # a newer push while it waits moves it on, rather than queueing another
        assert docs.on_push(conn, push(after="d" * 40)) == rid
        assert db.loads(conn.execute("SELECT params FROM requests WHERE id = ?", (rid,)).fetchone()[0])["commit"] == "d" * 40
    finally:
        conn.close()


def test_through_githubs_webhook(env, monkeypatch):  # noqa: F811
    monkeypatch.setenv("MB_GITHUB_WEBHOOK_SECRET", "s")
    body = json.dumps(push()).encode()
    r = env["client"].post("/v1/hooks/github", content=body, headers={
        "X-GitHub-Event": "push", "X-GitHub-Delivery": "d1", "Content-Type": "application/json",
        "X-Hub-Signature-256": "sha256=" + hmac.new(b"s", body, hashlib.sha256).hexdigest()})
    assert r.status_code == 202
    kinds = [x["kind"] for x in env["client"].get("/api/requests", headers=env["mac"]).json()]
    assert kinds == ["docs.publish"]


def test_core_keeps_each_page_and_lists_them(env):  # noqa: F811
    c, mac = env["client"], env["mac"]
    james = app_token(env["data"], "james", "iPhone")
    r = c.post("/v1/workspaces/ws_1/docs/publish", headers=james)
    assert r.status_code == 202
    rid = int(r.json()["job"].removeprefix("job_"))
    job = c.post("/api/requests/claim", json={"kinds": ["docs.publish"], "machine": "studio"}, headers=mac).json()
    assert job["id"] == rid and job["params"]["commit"] == "main" and job["params"]["person"] == "james"
    pages = [{"name": "index", "title": "Message Board developer docs", "source": None, "sha": "1",
              "url": "https://spacesheep.dev/@james/message-board-docs", "space": "u1"},
             {"name": "extensions", "title": "Message Board · Extensions and integrations", "sha": "2",
              "source": "docs/dev/extensions.md", "url": "https://spacesheep.dev/@james/message-board-extensions",
              "space": "u2"},
             {"name": "../evil", "url": "https://x"}, {"name": "bad", "url": "javascript:alert(1)"}]
    c.patch(f"/api/requests/{rid}", json={"status": "done", "message": "Published 2 of 2",
                                          "result": {"commit": SHA, "pages": pages}}, headers=mac)
    got = c.get("/v1/workspaces/ws_1/docs", headers=james).json()
    assert [d["name"] for d in got] == ["index", "extensions"]
    ext = got[1]
    assert ext["github_url"] == "https://github.com/jamescalam/message-board/blob/main/docs/dev/extensions.md"
    assert ext["page_url"] == "https://spacesheep.dev/@james/message-board-extensions" and ext["commit"] == SHA
    # the next publish knows what's there, so the node redeploys only what changed
    r = c.post("/v1/workspaces/ws_1/docs/publish", headers=james)
    nxt = c.post("/api/requests/claim", json={"kinds": ["docs.publish"], "machine": "studio"}, headers=mac).json()
    assert nxt["params"]["pages"]["extensions"] == {"url": ext["page_url"], "space": "u2", "sha": "2"}


def test_guests_cant_publish(env):  # noqa: F811
    conn = db.connect(env["data"] / "board.db")
    try:
        scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()["id"]
        conn.execute("UPDATE workspace_members SET role = 'guest' WHERE member_id = ?", (scene,))
    finally:
        conn.close()
    r = env["client"].post("/v1/workspaces/ws_1/docs/publish", headers=app_token(env["data"], "scene", "x"))
    assert r.status_code == 403


# ---------------------------------------------------------------- the node building and deploying


class FakeSpacesheep:
    """The Spacesheep extension's host: stage_begin and deploy, as the person it's asked for."""

    def __init__(self):
        self.calls: list[tuple[str, dict]] = []
        self.uploads: list[bytes] = []
        # as Spacesheep keeps them: each space's uuid and slug, the docs' own spaces already there
        spaces = json.loads((ROOT / "docs" / "dev" / "tools" / "spaces.json").read_text())
        self.spaces = {v["space"]: v["url"].rsplit("/", 1)[-1] for v in spaces.values()}

    def call(self, method, params, timeout=None):
        assert method == "mcp.call_tool" and params["person"] == "james"
        name, args = params["name"], params["arguments"]
        self.calls.append((name, args))
        if name == "stage_begin":
            out = {"upload_url": "https://mcp.spacesheep.dev/stage/private/tok", "already_staged": []}
        elif args.get("uuid"):                   # a new version of that space; an update never renames it
            assert "slug" not in args and args["uuid"] in self.spaces
            out = {"uuid": args["uuid"], "url": f"https://spacesheep.dev/@james/{self.spaces[args['uuid']]}",
                   "sha": "x"}
        else:                                    # a new space: a slug that's taken gets a suffix
            slug = args["slug"]
            while slug in self.spaces.values():
                slug += "-2"
            self.spaces[f"u-{slug}"] = slug
            out = {"uuid": f"u-{slug}", "url": f"https://spacesheep.dev/@james/{slug}", "sha": "x"}
        return {"content": [{"type": "text", "text": json.dumps(out)}], "isError": False}

    def serve(self, request):
        assert str(request.url).startswith("https://mcp.spacesheep.dev/stage/private/tok?path=index.html")
        self.uploads.append(request.content)
        return httpx.Response(200, json={"path": "index.html", "sha": hashlib.sha256(request.content).hexdigest()[:12],
                                         "size": len(request.content)})


def git(repo, *args):
    subprocess.run(["git", "-C", str(repo), *args], check=True, capture_output=True)


@pytest.fixture
def checkout(tmp_path):
    """A repo with today's docs/dev in it, and a clone of it as the node's checkout (origin)."""
    if shutil.which("uv") is None:
        pytest.skip("uv isn't installed")
    origin = tmp_path / "origin"
    shutil.copytree(ROOT / "docs" / "dev", origin / "docs" / "dev", ignore=shutil.ignore_patterns("out"))
    git(origin, "init", "-q", "-b", "main")
    git(origin, "-c", "user.name=t", "-c", "user.email=t@t", "add", ".")
    git(origin, "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "docs")
    node = tmp_path / "node-checkout"
    subprocess.run(["git", "clone", "-q", str(origin), str(node)], check=True)
    return origin, node


def test_the_node_publishes_only_the_pages_that_changed(checkout):
    origin, node = checkout
    sheep = FakeSpacesheep()
    pub = DocsPublisher(node, lambda: sheep, http=httpx.Client(transport=httpx.MockTransport(sheep.serve)))
    assert pub.available()

    message, result = pub.publish({"person": "james", "commit": "main", "pages": {}})
    names = [p["name"] for p in result["pages"]]
    assert {"index", "overview", "extensions", "stream", "core"} <= set(names) and "README" not in names
    assert result["changed"] == names and message.startswith(f"Published {len(names)} of {len(names)} doc pages")
    deploys = {a.get("slug") or a["uuid"]: a for n, a in sheep.calls if n == "deploy"}
    assert deploys["message-board-extensions"]["title"] == "Message Board · Extensions and integrations"
    index = json.loads((ROOT / "docs" / "dev" / "tools" / "spaces.json").read_text())["index"]
    # a page with a space already (spaces.json's) gets a new version of it, never a second space
    assert deploys[index["space"]]["emoji"] == "📋" and len(sheep.uploads) == len(names)
    assert next(p for p in result["pages"] if p["name"] == "index")["url"] == index["url"]
    assert not any(slug.endswith("-2") for slug in sheep.spaces.values())
    ext = next(p for p in result["pages"] if p["name"] == "extensions")
    assert ext["url"] == "https://spacesheep.dev/@james/message-board-extensions" and ext["source"] == "docs/dev/extensions.md"
    # a page links to the others' published pages, new ones included
    html = next(u for u in sheep.uploads if b"<title>Extensions and integrations" in u)
    assert b'href="https://spacesheep.dev/@james/message-board-stream"' in html

    # the same commit again: nothing to deploy
    known = {p["name"]: p for p in result["pages"]}
    sheep.calls.clear()
    message, again = pub.publish({"person": "james", "commit": "main", "pages": known})
    assert again["changed"] == [] and sheep.calls == [] and "haven't changed" in message

    # one doc changes on main: that page (and the index, which counts commits) goes up again
    doc = origin / "docs" / "dev" / "stream.md"
    doc.write_text(doc.read_text() + "\n\nOne more line.\n")
    git(origin, "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qam", "stream")
    message, third = pub.publish({"person": "james", "commit": "main", "pages": known})
    assert set(third["changed"]) == {"stream", "index"}
    # each into its own space: stream's, made by the first publish, and the index's from spaces.json
    assert sorted(a["uuid"] for n, a in sheep.calls if n == "deploy") == sorted([known["stream"]["space"], index["space"]])
    assert not any(slug.endswith("-2") for slug in sheep.spaces.values())
    assert third["commit"] == subprocess.run(["git", "-C", str(origin), "rev-parse", "HEAD"], capture_output=True,
                                             text=True).stdout.strip()
    # the node's own checkout (where people work) is untouched
    assert "One more line" not in (node / "docs" / "dev" / "stream.md").read_text()


def test_a_page_core_has_in_the_wrong_space_goes_home(checkout):
    """2026-10-05: a publish deployed by slug alone, so each page spaces.json names got a second space
    (message-board-cli-600b). The next publish puts the page back in its own space, though it hasn't
    changed, and core's record follows."""
    _, node = checkout
    sheep = FakeSpacesheep()
    pub = DocsPublisher(node, lambda: sheep, http=httpx.Client(transport=httpx.MockTransport(sheep.serve)))
    _, first = pub.publish({"person": "james", "commit": "main", "pages": {}})
    known = {p["name"]: dict(p) for p in first["pages"]}
    home = dict(known["cli"])
    known["cli"].update(url="https://spacesheep.dev/@james/message-board-cli-600b", space="u-message-board-cli-600b")
    sheep.spaces["u-message-board-cli-600b"] = "message-board-cli-600b"
    sheep.calls.clear()
    message, again = pub.publish({"person": "james", "commit": "main", "pages": known})
    assert again["changed"] == ["cli"] and message.startswith("Published 1 of")
    assert [a["uuid"] for n, a in sheep.calls if n == "deploy"] == [home["space"]]
    cli = next(p for p in again["pages"] if p["name"] == "cli")
    assert (cli["url"], cli["space"]) == (home["url"], home["space"])


def test_what_stops_a_publish(checkout, tmp_path):
    _, node = checkout
    assert not DocsPublisher(node, lambda: None).available()                 # no Spacesheep extension here
    assert not DocsPublisher(tmp_path / "nope", lambda: object()).available()  # no checkout
    assert not DocsPublisher("", lambda: object()).available()                 # the node hasn't chosen to

    class NotSignedIn(FakeSpacesheep):
        def call(self, method, params, timeout=None):
            return {"content": [{"type": "text", "text": "james hasn't signed in to Spacesheep"}], "isError": True}

    pub = DocsPublisher(node, lambda: NotSignedIn())
    with pytest.raises(DocsError, match="signed in"):
        pub.publish({"person": "james", "commit": "main", "pages": {}})
