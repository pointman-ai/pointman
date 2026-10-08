"""The apps' GitHub viewer (github_app.view, GET …/github/view; James, thread 649 [4424]): a PR's or a
commit's diff, or a file at a commit around its lines with how it changed in its PR. GitHub is the
stand-in from test_github_app, with the calls the viewer adds."""

import base64
import re

import httpx
import pytest

from messageboard.server import github_app
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_github_app import FakeGitHub, connect, fake, made  # noqa: F401  (fixtures)

REPO = "pointman-ai/message-board"
PATCH = "@@ -1,3 +1,4 @@\n import os\n+import re\n def main():\n     pass"
SOURCE = "import os\nimport re\n\ndef main():\n    pass\n"


class ViewGitHub(FakeGitHub):
    """The stand-in, plus what the viewer asks: a PR's files, a commit's, a file's content, a commit's PRs."""

    def __init__(self):
        super().__init__()
        self.asked: list[str] = []

    def __call__(self, request: httpx.Request) -> httpx.Response:
        path = request.url.raw_path.decode().split("?")[0]
        self.asked.append(path)
        auth = request.headers.get("authorization", "")
        if auth == "Bearer inst-77" and path.startswith(f"/repos/{REPO}/"):
            rest = path[len(f"/repos/{REPO}/"):]
            if rest == "pulls/42/files":
                return httpx.Response(200, json=[
                    {"filename": "src/app.py", "status": "modified", "additions": 1, "deletions": 0, "patch": PATCH},
                    {"filename": "logo.png", "status": "added", "additions": 0, "deletions": 0}])
            if rest == "commits/abc1234" and "files" not in request.url.query.decode():
                return httpx.Response(200, json={"sha": "abc1234" + "0" * 33, "commit": {"message": "Pills\n\nBody"},
                                                 "files": [{"filename": "src/app.py", "status": "modified",
                                                            "additions": 1, "deletions": 0, "patch": PATCH}]})
            if rest == "contents/src/app.py" and request.url.params.get("ref") == "abc1234":
                return httpx.Response(200, json={"encoding": "base64", "size": len(SOURCE),
                                                 "content": base64.b64encode(SOURCE.encode()).decode()})
            if rest == "contents/assets/%5Bid%5D/logo.png":
                return httpx.Response(200, json={"encoding": "base64", "content": base64.b64encode(b"\x89PNG\xff\xfe").decode()})
            if rest == "commits/abc1234/pulls":
                return httpx.Response(200, json=[{"number": 42, "title": "Install the App", "state": "open",
                                                  "draft": False, "merged_at": None}])
            if re.fullmatch(r"commits/[0-9a-f]+/pulls", rest):
                return httpx.Response(200, json=[])
        return super().__call__(request)


@pytest.fixture
def gh(made, monkeypatch):  # noqa: F811
    f = ViewGitHub()
    monkeypatch.setattr(github_app, "http", lambda: httpx.Client(transport=httpx.MockTransport(f), timeout=5))
    github_app._views.clear()
    made["fake"] = f
    connect(made)
    return made


def view(made, url):
    return made["client"].get("/v1/workspaces/ws_1/github/view", params={"url": url}, headers=made["james"])


def test_a_pr_and_a_commit_show_their_diff(gh):
    r = view(gh, f"https://github.com/{REPO}/pull/42/files")
    assert r.status_code == 200, r.text
    got = r.json()
    assert (got["kind"], got["repo"], got["pull"], got["lines"]) == (
        "pull", REPO, {"number": 42, "title": "Install the App", "state": "open"}, None)
    assert got["files"][0] == {"path": "src/app.py", "previous_path": None, "status": "modified", "additions": 1,
                               "deletions": 0, "patch": PATCH}
    assert got["files"][1]["patch"] is None            # a binary: GitHub gives no patch

    got = view(gh, f"https://github.com/{REPO}/commit/abc1234").json()
    assert (got["kind"], got["title"], [f["path"] for f in got["files"]]) == ("commit", "Pills", ["src/app.py"])


def test_a_file_link_shows_the_file_at_its_lines_and_its_change_in_the_pr(gh):
    got = view(gh, f"https://github.com/{REPO}/blob/abc1234/src/app.py#L2-L4").json()
    assert (got["kind"], got["ref"], got["lines"], got["title"]) == ("file", "abc1234", [2, 4], "app.py")
    assert got["file"] == {"path": "src/app.py", "text": SOURCE, "language": "python", "truncated": False}
    assert got["pull"]["number"] == 42
    assert [f["path"] for f in got["files"]] == ["src/app.py"] and got["files"][0]["patch"] == PATCH
    # kept for a minute, but the lines are each link's own
    asked = len(gh["fake"].asked)
    again = view(gh, f"https://github.com/{REPO}/blob/abc1234/src/app.py#L5").json()
    assert again["lines"] == [5, 5] and len(gh["fake"].asked) == asked

    # a binary file, at a path GitHub wants encoded: no text, and no PR
    got = view(gh, f"https://github.com/{REPO}/blob/def5678/assets/%5Bid%5D/logo.png").json()
    assert got["file"]["path"] == "assets/[id]/logo.png" and got["file"]["text"] is None
    assert got["pull"] is None and got["files"] == []


def test_what_the_viewer_wont_show(gh):
    # another owner, without the App: the app opens the link on GitHub instead
    r = view(gh, "https://github.com/torvalds/linux/pull/1")
    assert r.status_code == 404
    # never another API path through a file link
    r = view(gh, f"https://github.com/{REPO}/blob/main/../../../user")
    assert r.status_code == 400 and not any("/user" == p for p in gh["fake"].asked)
    assert view(gh, "https://github.com/a/b/issues/3").status_code == 400
    assert view(gh, "https://evil.example/a/b/pull/1").status_code == 400
