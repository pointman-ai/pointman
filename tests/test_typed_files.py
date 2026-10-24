"""Files' calls from files_service.proto (TYPES-5, docs/dev/types.md): through /next, over today's /v1 routes. Bytes
come in by an upload (their own byte path, never JSON); a file is made of them, versioned, noted, found on its posts
and deleted. Who sees a file is /v1's rule: its posts' readers, or only its uploader until it's posted."""

import hashlib

from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_v1 import png, upload

NEXT = "/v1/workspaces/ws_1"


def general(c, who) -> str:
    return next(ch["id"]["value"] for ch in c.get(f"{NEXT}/channels", headers=who).json()["channels"]
                if ch.get("name") == "general")


def thread_with(c, who, title, file_id, *words) -> None:
    """A new thread in #general whose first post is `words` and the file."""
    r = c.post(f"{NEXT}/threads", headers=who, json={"channel": {"value": general(c, who)}, "title": title, "blocks": [
        *({"text": {"markdown": w}} for w in words), {"files": {"files": [{"file": {"value": file_id}}]}}]})
    assert r.status_code == 201, r.text


def test_a_file_made_versioned_posted_and_deleted_through_the_typed_routes(env):  # noqa: F811
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    data = png()
    sha = hashlib.sha256(data).hexdigest()
    r = c.post(f"{NEXT}/uploads", headers=james, json={"sha256": sha, "size": str(len(data)), "mime": "image/png"})
    assert r.status_code == 201, r.text
    up = r.json()["upload"]
    assert up["via"] == "VIA_CORE" and up["id"]["value"].startswith("upl_") and not up.get("done")
    assert c.post(f"{NEXT}/uploads/{up['id']['value']}:complete", headers=james).status_code == 409   # bytes first
    upload(c, james, data)                                  # the bytes, through /v1's own byte path
    again = c.post(f"{NEXT}/uploads", headers=james, json={"sha256": sha, "size": str(len(data))}).json()["upload"]
    assert again["done"] and "id" not in again              # nothing to send

    body = {"name": "loft.png", "caption": "first light", "renditions": [{"sha256": sha, "name": "loft.png"}],
            "requestId": "f1"}
    r = c.post(f"{NEXT}/files", headers=james, json=body)
    assert r.status_code == 201, r.text
    f = r.json()["file"]
    assert f["id"]["value"].startswith("file_") and f["name"] == "loft.png" and f["project"] == "board"
    assert "image" in f and f["versionCount"] == 1 and f["path"].startswith("board/uploads/james/")
    latest = f["latest"]
    assert latest["number"] == 1 and latest["caption"] == "first light" and latest["id"]["value"].startswith("ver_")
    me = r.json()["linked"]["members"][0]
    assert me["handle"] == "james" and latest["by"] == me["id"]
    rend = latest["renditions"][0]
    assert rend["role"] == "image" and rend["mime"] == "image/png" and rend["size"] == str(len(data))
    assert rend["sha256"] == sha and c.get(rend["url"]).content == data
    assert c.post(f"{NEXT}/files", headers=james, json=body).json()["file"]["id"] == f["id"]   # the same request again

    # not posted yet: only its uploader sees it
    assert c.get(f"{NEXT}/files/{f['id']['value']}", headers=scene).status_code == 404
    thread_with(c, james, "Loft", f["id"]["value"], "v1")
    got = c.get(f"{NEXT}/files/{f['id']['value']}", headers=editor)
    assert got.status_code == 200, got.text
    [read] = got.json()["file"]["versions"]   # (an image's size is measured after it's made, so it's here now)
    assert read["id"] == latest["id"] and read["renditions"][0]["sha256"] == sha
    assert got.json()["file"]["image"] == {"width": 64, "height": 48}
    on = c.get(f"{NEXT}/files/{f['id']['value']}/posts", headers=editor)
    assert on.status_code == 200, on.text
    [where] = on.json()["filePosts"]
    assert where["thread"]["title"] == "Loft" and where["post"]["thread"] == where["thread"]["id"]

    # a new version, newest first; listed by kind and by words
    data2 = png((40, 40, 200))
    upload(c, james, data2)
    r = c.post(f"{NEXT}/files/{f['id']['value']}/versions", headers=scene, json={
        "renditions": [{"sha256": hashlib.sha256(data2).hexdigest(), "name": "loft.png"}], "caption": "bluer"})
    assert r.status_code == 201, r.text
    v2 = r.json()["file"]
    assert v2["versionCount"] == 2 and [v["number"] for v in v2["versions"]] == [2, 1]
    listed = c.get(f"{NEXT}/files", headers=editor, params={"kind": "FILE_KIND_IMAGE"}).json()["files"]
    assert listed[0]["id"] == f["id"] and listed[0]["latest"]["number"] == 2
    assert c.get(f"{NEXT}/files", headers=editor, params={"query": "nothing-like-it"}).json().get("files", []) == []
    assert c.get(f"{NEXT}/files", headers=editor, params={"kind": "FILE_KIND_VIDEO"}).json().get("files", []) == []

    # deleting: a person's, its uploader's or an owner's
    assert c.delete(f"{NEXT}/files/{f['id']['value']}", headers=scene).status_code == 403
    assert c.delete(f"{NEXT}/files/{f['id']['value']}", headers=editor).status_code == 403
    r = c.delete(f"{NEXT}/files/{f['id']['value']}", headers=james)
    assert r.status_code == 200 and r.json() == {}, r.text
    assert c.get(f"{NEXT}/files/{f['id']['value']}", headers=james).status_code == 404


def test_notes_on_a_file_through_the_typed_routes(env):  # noqa: F811
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    up = upload(c, james, png())
    f = c.post(f"{NEXT}/files", json={"name": "shot.png", "renditions": [{"sha256": up["sha256"],
               "name": "shot.png"}]}, headers=james).json()["file"]
    thread_with(c, james, "Shot", f["id"]["value"])
    r = c.post(f"{NEXT}/notes", headers=scene, json={"file": f["id"], "text": "too dark here", "x": 0.4, "y": 0.6})
    assert r.status_code == 201, r.text
    n = r.json()["note"]
    assert n["file"] == f["id"] and n["version"] == f["latest"]["id"] and n["x"] == 0.4
    assert n["author"] == r.json()["linked"]["members"][0]["id"]
    later = c.post(f"{NEXT}/notes", headers=james, json={"file": f["id"], "text": "at 2s",
                                                         "timecode": "2s"}).json()["note"]
    assert later["timecode"] == "2s"
    listed = c.get(f"{NEXT}/notes", headers=editor, params={"file": f["id"]["value"]})
    assert listed.status_code == 200, listed.text
    assert [x["text"] for x in listed.json()["notes"]] == ["at 2s", "too dark here"]
    first = c.get(f"{NEXT}/notes", headers=editor, params={"file": f["id"]["value"], "limit": 1}).json()
    assert [x["id"] for x in first["notes"]] == [later["id"]] and first["page"]["next"] == later["id"]["value"]
    rest = c.get(f"{NEXT}/notes", headers=editor, params={"file": f["id"]["value"], "after": first["page"]["next"]}).json()
    assert [x["id"] for x in rest["notes"]] == [n["id"]]
    # anyone resolves; only the writer changes the words; the writer or an owner deletes
    r = c.patch(f"{NEXT}/notes/{n['id']['value']}", headers=james, json={"resolved": True})
    assert r.status_code == 200 and r.json()["note"]["resolved"], r.text
    assert c.patch(f"{NEXT}/notes/{n['id']['value']}", headers=james, json={"text": "fine"}).status_code == 403
    assert c.delete(f"{NEXT}/notes/{later['id']['value']}", headers=scene).status_code == 403
    r = c.delete(f"{NEXT}/notes/{n['id']['value']}", headers=james)
    assert r.status_code == 200 and r.json() == {}
    assert [x["text"] for x in c.get(f"{NEXT}/notes", headers=editor, params={"file": f["id"]["value"]}).json()["notes"]] \
        == ["at 2s"]


def test_what_the_typed_files_routes_refuse(env):  # noqa: F811
    c, james = env["client"], env["james"]
    good = {"sha256": "0" * 64, "name": "x.png"}
    for path, body, field in ((f"{NEXT}/uploads", {"sha256": "nope", "size": "1"}, "sha256"),
                              (f"{NEXT}/uploads", {"sha256": "0" * 64, "size": "-1"}, "size"),
                              (f"{NEXT}/files", {"name": "x", "renditions": []}, "renditions"),
                              (f"{NEXT}/files", {"name": "", "renditions": [good]}, "name"),
                              (f"{NEXT}/files", {"name": "x", "renditions": [{**good, "role": "Big Role"}]}, "renditions"),
                              (f"{NEXT}/files", {"name": "x", "renditions": [{**good, "width": 0}]}, "renditions"),
                              (f"{NEXT}/files", {"name": "x", "kind": "FILE_KIND_UNSPECIFIED", "renditions": [good]}, "kind"),
                              (f"{NEXT}/notes", {"file": {"value": "file_1"}, "text": ""}, "text"),
                              (f"{NEXT}/notes", {"file": {"value": "file_1"}, "text": "x", "x": 1.5}, "x"),
                              (f"{NEXT}/notes", {"file": {"value": "file_1"}, "text": "x", "timecode": "-1s"}, "timecode")):
        r = c.post(path, headers=james, json=body)
        assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"].startswith(field), (body, r.text)
    r = c.post(f"{NEXT}/files", headers=james, json={"name": "x", "renditions": [good]})   # bytes it hasn't sent
    assert r.status_code == 400 and "upload" in r.text
    assert c.get(f"{NEXT}/files", headers=james, params={"limit": 101}).status_code == 422
    assert c.get(f"{NEXT}/files/file_99999", headers=james).status_code == 404
    assert c.post(f"{NEXT}/uploads/upl_{'0' * 32}:complete", headers=james).status_code == 404
    assert c.post(f"{NEXT}/files", headers=env["mac"], json={"name": "x", "renditions": [good]}).status_code == 403
