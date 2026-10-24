"""An extension's own files (v1/extfiles.py; EXT-62, James, thread 18342 [18417]): a node puts, lists and gets
them for an extension it reports installed, as versioned files in the workspace's `ext-<id>` project that the
apps show. Never another extension's, never for one it hasn't, never as anyone but a node."""

import json
from unittest.mock import ANY

from messageboard.server import db
from tests.conftest import put_in_catalogue
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_v1 import app_token, upload

CVE = ('[extension]\nid = "cve"\nname = "CVE tracker"\nversion = "0.1.0"\npublisher = "aurelio"\n'
       'summary = "Recent advisories, and the ones that hit us."\nplatforms = ["macos-arm64", "linux-x86_64"]\n\n'
       '[run]\ncommand = ["python", "-m", "pointman_cve"]\nruntime = "python3.12"\n')
ASK = {"machine": "studio"}


def installed(c, mac, *extensions: str) -> None:
    """studio's node reports these extensions installed (node health)."""
    parts = [{"id": f"extension/{e}", "kind": "extension", "version": "0.1.0", "state": "ok"} for e in extensions]
    assert c.post("/v1/node/health", json={"machine": "studio", "parts": parts}, headers=mac).status_code == 200


def test_an_extension_puts_lists_and_gets_its_own_files_with_their_versions(env):  # noqa: F811
    c, mac = env["client"], env["mac"]
    put_in_catalogue(env["data"] / "board.db", {"extension.toml": CVE})
    put = lambda path, text: c.put(f"/v1/node/extfiles/cve/{path}", params=ASK, json={"text": text},  # noqa: E731
                                   headers=mac)
    # only once studio's node reports it installed
    assert put("impacts/mb-607.json", "{}").status_code == 403
    assert c.get("/v1/node/extfiles/cve", params=ASK, headers=mac).status_code == 403
    installed(c, mac, "cve")

    first = json.dumps({"advisory": "GHSA-1", "project": "MB", "status": "open"})
    assert put("impacts/mb-607.json", first).json() == {"path": "impacts/mb-607.json", "version": 1}
    assert put("impacts/mb-607.json", first).json()["version"] == 1          # the same text: no new version
    fixed = json.dumps({"advisory": "GHSA-1", "project": "MB", "status": "fixed", "prs": [42]})
    assert put("impacts/mb-607.json", fixed).json() == {"path": "impacts/mb-607.json", "version": 2}
    assert put("recent.md", "# Recent\n- GHSA-1 ✓\n").json() == {"path": "recent.md", "version": 1}

    listed = c.get("/v1/node/extfiles/cve", params={**ASK, "prefix": "impacts/"}, headers=mac).json()["files"]
    assert [(f["path"], f["version"], f["by"]) for f in listed] == [("impacts/mb-607.json", 2, "studio")]
    assert listed[0]["updated_at"].endswith("Z")
    every = c.get("/v1/node/extfiles/cve", params=ASK, headers=mac).json()["files"]
    assert [f["path"] for f in every] == ["impacts/mb-607.json", "recent.md"]
    assert c.get("/v1/node/extfiles/cve", params={**ASK, "prefix": "advisories/"}, headers=mac).json() == {"files": []}

    get = lambda path, **q: c.get(f"/v1/node/extfiles/cve/{path}", params={**ASK, **q}, headers=mac)  # noqa: E731
    newest = get("impacts/mb-607.json").json()
    assert {k: newest[k] for k in ("path", "version", "text", "by")} == {
        "path": "impacts/mb-607.json", "version": 2, "text": fixed, "by": "studio"}
    assert newest["updated_at"] == listed[0]["updated_at"]
    assert get("impacts/mb-607.json", version=1).json()["text"] == first
    assert get("recent.md").json()["text"] == "# Recent\n- GHSA-1 ✓\n"
    for missing, says in ((get("impacts/mb-607.json", version=3), "no file impacts/mb-607.json at version 3"),
                          (get("impacts/mb-1.json"), "no file impacts/mb-1.json")):
        assert missing.status_code == 404 and missing.json()["error"]["message"] == says

    # in the workspace as the "CVE tracker files" project, so the apps show them and their versions
    conn = db.connect(env["data"] / "board.db")
    project = conn.execute("SELECT name, workspace_id FROM projects WHERE slug = 'ext-cve'").fetchone()
    assert (project["name"], project["workspace_id"]) == ("CVE tracker files", 1)
    james = app_token(env["data"], "james", "iPhone")
    files = c.get("/v1/workspaces/ws_1/files", params={"project": "ext-cve"}, headers=james).json()["files"]
    assert sorted((f["path"], f["versionCount"]) for f in files) == [("impacts/mb-607.json", 2), ("recent.md", 1)]
    # each put audited, by the machine, the same text's too
    audited = [(r["target"], json.loads(r["detail"])) for r in conn.execute(
        "SELECT target, detail FROM audit WHERE action = 'extfile.put' ORDER BY id")]
    assert [(t, d["version"], d["new"], d["machine"]) for t, d in audited] == [
        ("cve/impacts/mb-607.json", 1, True, "studio"), ("cve/impacts/mb-607.json", 1, False, "studio"),
        ("cve/impacts/mb-607.json", 2, True, "studio"), ("cve/recent.md", 1, True, "studio")]


def test_never_another_extensions_files_nor_for_one_not_installed(env):  # noqa: F811
    c, mac, james = env["client"], env["mac"], env["james"]
    installed(c, mac, "cve", "obs")
    assert c.put("/v1/node/extfiles/cve/a.json", params=ASK, json={"text": "cve's"}, headers=mac).status_code == 200
    # obs, installed beside it, has files of its own and never sees cve's
    assert c.get("/v1/node/extfiles/obs", params=ASK, headers=mac).json() == {"files": []}
    assert c.get("/v1/node/extfiles/obs/a.json", params=ASK, headers=mac).status_code == 404
    assert c.put("/v1/node/extfiles/obs/a.json", params=ASK, json={"text": "obs's"}, headers=mac).json()["version"] == 1
    assert c.get("/v1/node/extfiles/cve/a.json", params=ASK, headers=mac).json()["text"] == "cve's"
    # an extension studio hasn't, another machine's, as a person, or no extension's id: refused
    refused = [c.get("/v1/node/extfiles/rota", params=ASK, headers=mac),
               c.get("/v1/node/extfiles/rota/a.json", params=ASK, headers=mac),
               c.put("/v1/node/extfiles/rota/a.json", params=ASK, json={"text": "x"}, headers=mac),
               c.get("/v1/node/extfiles/cve/a.json", params={"machine": "nixos"}, headers=mac),
               c.get("/v1/node/extfiles/cve/a.json", params=ASK, headers=james),
               c.put("/v1/node/extfiles/cve/a.json", params=ASK, json={"text": "x"}, headers=james)]
    assert [r.status_code for r in refused] == [403] * 6
    assert "rota isn't installed on studio" in refused[0].json()["error"]["message"]
    assert c.get("/v1/node/extfiles/Cve", params=ASK, headers=mac).status_code == 400
    conn = db.connect(env["data"] / "board.db")
    assert [r[0] for r in conn.execute("SELECT slug FROM projects WHERE slug LIKE 'ext-%' ORDER BY slug")] == [
        "ext-cve", "ext-obs"]
    # named by its id when no release of it is in the workspace's catalogue
    assert conn.execute("SELECT name FROM projects WHERE slug = 'ext-obs'").fetchone()[0] == "obs files"


def test_bad_paths_and_too_much_text_are_refused(env):  # noqa: F811
    c, mac = env["client"], env["mac"]
    installed(c, mac, "cve")
    put = lambda path, text="x": c.put(f"/v1/node/extfiles/cve/{path}", params=ASK, json={"text": text},  # noqa: E731
                                       headers=mac)
    for bad in ("/abs.json", "a/..b", "Upper.json", "a b.json", "a:b", "x" * 201, "impacts//x.toml", "impacts/"):
        r = put(bad)
        assert r.status_code == 400, (bad, r.text)
        assert r.json()["error"]["message"].startswith("path: relative, at most 200 characters"), bad
        assert c.get(f"/v1/node/extfiles/cve/{bad}", params=ASK, headers=mac).status_code == 400, bad
    assert put("").status_code == 400
    assert put("x" * 200).status_code == 200 and put("a-b_c/d.e/f").status_code == 200
    for bad in ("../", "/", "/impacts", "impacts//"):
        r = c.get("/v1/node/extfiles/cve", params={**ASK, "prefix": bad}, headers=mac)
        assert r.status_code == 400 and r.json()["error"]["message"].startswith("prefix: relative"), bad
    assert c.get("/v1/node/extfiles/cve", params={**ASK, "prefix": "a-b_c/d.e/"}, headers=mac).json()["files"] == [
        {"path": "a-b_c/d.e/f", "version": 1, "updated_at": ANY, "by": "studio"}]
    extra = c.put("/v1/node/extfiles/cve/a.json", params=ASK, json={"text": "x", "path": "b"}, headers=mac)
    assert extra.status_code == 422
    # at most 256 KiB, as UTF-8: more characters than that are refused before the route counts bytes (EXT-63)
    assert put("big.txt", "x" * (256 << 10)).json() == {"path": "big.txt", "version": 1}
    r = put("big.txt", "x" * ((256 << 10) + 1))
    assert r.status_code == 422 and "text" in r.text, r.text
    r = put("big.txt", "é" * ((128 << 10) + 1))
    assert r.status_code == 413 and r.json()["error"]["message"].startswith("text: at most 256 KiB"), r.text
    assert c.get("/v1/node/extfiles/cve/big.txt", params=ASK, headers=mac).json()["version"] == 1


def test_at_most_max_files_and_plain_text_unless_a_known_type(env, monkeypatch):  # noqa: F811
    from messageboard.server.v1 import extfiles

    c, mac = env["client"], env["mac"]
    installed(c, mac, "cve")
    put = lambda path, text="x": c.put(f"/v1/node/extfiles/cve/{path}", params=ASK, json={"text": text},  # noqa: E731
                                       headers=mac)
    monkeypatch.setattr(extfiles, "MAX_FILES", 3)
    for path in ("a.toml", "b.md", "c.html"):
        assert put(path).status_code == 200, path
    r = put("d.json")
    assert r.status_code == 409 and r.json()["error"]["message"] == "cve keeps 3 files already: write to one of them"
    assert put("a.toml", "y").json() == {"path": "a.toml", "version": 2}      # a new version of one is fine
    conn = db.connect(env["data"] / "board.db")
    mimes = dict(conn.execute("""SELECT a.path, f.mime FROM assets a JOIN versions v ON v.id = a.latest_version_id
                                 JOIN files f ON f.version_id = v.id
                                 JOIN projects p ON p.id = a.project_id WHERE p.slug = 'ext-cve'""").fetchall())
    assert mimes == {"a.toml": "application/toml", "b.md": "text/markdown", "c.html": "text/plain"}
    assert [extfiles.mime_of(p) for p in ("x.json", "x.txt", "x.svg", "dir.md/x", "noend")] == [
        "application/json", "text/plain", "text/plain", "text/plain", "text/plain"]


def test_a_version_someone_adds_in_the_apps_too_big_for_text_is_refused(env):  # noqa: F811
    """The files are an ordinary project's: a person may add a version from the apps. One bigger than an
    extension's text is refused, never read whole."""
    c, mac = env["client"], env["mac"]
    installed(c, mac, "cve")
    assert c.put("/v1/node/extfiles/cve/notes.md", params=ASK, json={"text": "# Notes"}, headers=mac).status_code == 200
    james = app_token(env["data"], "james", "iPhone")
    file = c.get("/v1/workspaces/ws_1/files", params={"project": "ext-cve"}, headers=james).json()["files"][0]
    big = upload(c, james, b"x" * ((256 << 10) + 1), mime="text/markdown")
    added = c.post(f"/v1/workspaces/ws_1/files/{file['id']['value']}/versions", headers=james, json={
        "renditions": [{"sha256": big["sha256"], "name": "notes.md", "role": "document"}]})
    assert added.status_code == 201, added.text
    r = c.get("/v1/node/extfiles/cve/notes.md", params=ASK, headers=mac)
    assert r.status_code == 409
    assert r.json()["error"]["message"] == "notes.md at version 2 is 262,145 bytes: more than 256 KiB of text"
    older = c.get("/v1/node/extfiles/cve/notes.md", params={**ASK, "version": 1}, headers=mac)
    assert older.json()["text"] == "# Notes"
