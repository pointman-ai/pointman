"""Deliveries: a file node to node (docs/dev/deliveries.md; PFE-18, thread 13661). Core chains the jobs as each ends
(file.offer on S → file.fetch on D, and when that fails file.upload on S → file.fetch from core) and keeps the record:
an asset version, held on the machines when it came directly, and a post naming the receiving agent. The nodes are
faked by PATCHing their jobs, as a node's token does."""

import gzip
import hashlib
import json
import threading
import time

import pytest
from fastapi.testclient import TestClient

from messageboard.server import db, deliveries, mcp_tools, names
from messageboard.server.app import create_app
from tests import fake_waker
from tests.test_board import call, channel_id, line
from tests.test_node_sessions import command, node
from tests.test_server import make_token, upload

KINDS = ["file.offer", "file.fetch", "file.upload"]
STUDIO = {"t": "hello", "protocol": 2, "node": "studio-rs", "machine": "studio", "version": "0.1.0", "kinds": KINDS}
MAC = {**STUDIO, "node": "mac-m4-rs", "machine": "mac-m4"}
# where studio's node offers a file: its iroh endpoint, and the offer's own key (node/src/fileoffer.rs)
OFFER = {"iroh": "5e" * 32, "relay": "https://euc1-1.relay.n0.iroh.link./", "addrs": ["192.168.1.20:41641"],
         "key": "a7" * 32}
BIG = 12_000_000_000
SHA = "c0" * 32
SENT = "/home/j/renders/C0028.mov"
LANDED = "/Users/j/Pointman/Inbox/renders/C0028/C0028.mov"


@pytest.fixture
def core(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_STREAM", "1")
    monkeypatch.setattr(mcp_tools, "REPORT_WAIT", 0.3)
    with TestClient(create_app(tmp_path)) as c:
        studio = make_token(tmp_path, "studio", "agent")             # the sending machine's node
        mac = make_token(tmp_path, "mac", "agent")                   # the receiving machine's (mac-m4)
        james = make_token(tmp_path, "james", "member", "human")
        editor = make_token(tmp_path, "editor", "member", "agent")   # registered on mac-m4
        scene = make_token(tmp_path, "scene", "member", "agent")     # registered on studio
        conn = db.connect(tmp_path / "board.db")
        register(conn, "editor", "mac-m4")
        register(conn, "scene", "studio")
        register(conn, "ghost", None)
        general = channel_id(c, james, "general")
        tid = c.post(f"/api/channels/{general}/messages", headers=james, json={"body": "the grade, today"}).json()["id"]
        yield {"c": c, "conn": conn, "studio": studio, "mac": mac, "james": james, "editor": editor, "scene": scene,
               "general": general, "tid": tid, "data": tmp_path}
        conn.close()


def register(conn, handle: str, machine: str | None) -> None:
    """An agent in the registry, on a machine (agent_settings, as v1/agents.py registers it)."""
    mid = db.ensure_member(conn, handle, handle.title(), "agent", None)
    conn.execute("""INSERT INTO agent_settings (member_id, workspace_id, machine_id, folder, source, updated_at)
                    VALUES (?, 1, ?, ?, 'test', 0) ON CONFLICT (member_id) DO UPDATE SET machine_id = excluded.machine_id""",
                 (mid, names.machine_number(conn, machine), f"~/agents/{handle}"))


def jobs(conn) -> list[dict]:
    return [{**dict(r), "params": db.loads(r["params"], {}), "result": db.loads(r["result"])}
            for r in conn.execute("SELECT *, (SELECT name FROM machines WHERE id = requests.machine_id) AS machine FROM requests WHERE kind LIKE 'file.%' ORDER BY id")]


def finish(c, headers, job_id: int, status: str = "done", message: str | None = None, **result):
    r = c.patch(f"/api/requests/{job_id}", headers=headers,
                json={"status": status, **({"message": message} if message else {}),
                      **({"result": result} if result else {})})
    assert r.status_code == 200, r.text


def offered(sha=SHA, size=BIG, name="C0028.mov", rel=None, offer=OFFER, path=SENT) -> dict:
    """file.offer's result: what S hashed (and where it is there), and where it offers it."""
    return {"sha256": sha, "size": size, "name": name, "mime": "video/quicktime", "mtime": 1760000000.5, "rel": rel,
            "path": path, "offer": offer}


def deliver(c, headers, **body):
    return c.post("/v1/node/deliveries", headers=headers, json={"path": SENT, "to": "@editor", **body})


def message(c, headers, mid: int) -> dict:
    r = c.get(f"/api/messages/{mid}", headers=headers)
    assert r.status_code == 200, r.text
    return r.json()


@pytest.mark.both_cores
def test_a_direct_delivery_lands_held_on_both_machines_and_posts_naming_the_agent(core):
    """`pointman push C0028.mov --to @editor --into renders/C0028 --thread N` on studio: job 1 offers it there; done,
    job 2 fetches it into mac-m4's inbox over iroh, with the offer and its key; done, the record: a version of
    deliveries/renders/C0028/C0028.mov, its bytes held on mac-m4 and studio (not the board: /media is a 404 saying
    where, and they aren't stored bytes), and a post in the thread, attached, that @mentions editor."""
    c, conn, studio, mac, james, tid = (core[k] for k in ("c", "conn", "studio", "mac", "james", "tid"))
    with node(c, studio, STUDIO) as s, node(c, mac, MAC) as d:
        r = deliver(c, studio, into="renders/C0028", in_thread=tid, text="the grade", by="xfer")
        assert r.status_code == 200, r.text
        started = r.json()
        one = started["id"]
        assert started == {"id": one, "from": "studio", "to_machine": "mac-m4", "to_agent": "editor"}
        cmd = command(s)
        assert (cmd["id"], cmd["kind"], cmd["machine"]) == (one, "file.offer", "studio")
        delivery = {"to": "@editor", "to_machine": "mac-m4", "into": "renders/C0028",
                    "post": {"channel_id": core["general"], "in_thread": tid},
                    "caption": "the grade", "by": "xfer", "path": SENT}
        assert cmd["params"] == {"path": SENT, "delivery": delivery}
        follow = lambda: c.get(f"/v1/node/deliveries/{one}", headers=studio).json()      # noqa: E731
        assert (follow()["status"], follow()["job"]["kind"]) == ("running", "file.offer")     # its node has it

        finish(c, studio, one, **offered())
        first, second = jobs(conn)
        assert first["result"]["next"] == f"job_{second['id']}"
        assert (second["kind"], second["machine"], second["created_by"]) == ("file.fetch", "mac-m4", "studio")
        file = {"sha256": SHA, "size": BIG, "name": "C0028.mov", "mime": "video/quicktime", "mtime": 1760000000.5,
                "rel": None, "path": SENT}
        assert second["params"] == {"sha256": SHA, "size": BIG, "name": "C0028.mov", "into": "renders/C0028",
                                    "from": "studio", "offer": OFFER,
                                    "delivery": {**delivery, "id": one, "file": file}}
        assert command(d)["id"] == second["id"]
        # the offer's key is D's node's alone: not in a listing of jobs
        listed = {j["id"]: j for j in c.get("/api/requests", headers=james).json()}
        assert listed[second["id"]]["params"]["offer"] == {k: v for k, v in OFFER.items() if k != "key"}
        assert "key" not in listed[one]["result"]["offer"]
        r = c.get(f"/v1/workspaces/ws_1/jobs/job_{second['id']}", headers=james)
        assert r.status_code == 200, r.text
        fetch = r.json()["job"]["params"]["fileFetch"]                  # GetJob: the typed FileFetchParams
        assert "key" not in fetch["offer"] and fetch["offer"]["iroh"] and fetch["sha256"] == SHA
        c.patch(f"/api/requests/{second['id']}", headers=mac,
                json={"status": "running", "message": "4.1 of 12.0 GB, 112 MB/s", "progress": 34.2})
        now = follow()
        assert (now["status"], now["job"]) == ("running", {"id": second["id"], "kind": "file.fetch",
                                                           "status": "running", "message": "4.1 of 12.0 GB, 112 MB/s",
                                                           "progress": 34.2})
        finish(c, mac, second["id"], path=LANDED, size=BIG, sha256=SHA, via="direct", seconds=107.1, mb_s=112.04,
               fetched=BIG, ranges=1431, drops=0)

    done = follow()
    landed = done["delivered"]
    assert (done["status"], landed["path"], landed["via"]) == ("done", LANDED, "direct")
    assert c.get(f"/v1/node/deliveries/job_{one}", headers=james).json() == done      # a member follows it too
    assert c.get(f"/api/deliveries/{one}", headers=core["editor"]).status_code == 403  # (agents use MCP)

    post = message(c, james, landed["message_id"])
    assert post["body"] == f"@editor the grade\n→ mac-m4:{LANDED} · 12.0 GB · direct, 112 MB/s"
    assert (post["channel_id"], post["in_thread"], post["author"]["handle"], post["mentions"]) == (
        core["general"], tid, "studio", ["editor"])
    assert [a["asset"]["id"] for a in post["attachments"]] == [landed["asset_id"]]

    asset = c.get(f"/api/assets/{landed['asset_id']}", headers=james).json()
    assert (asset["path"], asset["kind"], asset["project"]["slug"]) == \
        ("deliveries/renders/C0028/C0028.mov", "other", "deliveries")
    v = asset["versions"][0]
    assert (v["id"], v["number"], v["published_by"], v["caption"]) == (landed["version_id"], 1, "xfer", "the grade")
    assert v["source"] == {"path": SENT, "size": BIG, "mtime": 1760000000.5, "host": "studio"}
    assert v["meta"]["delivered"] == {"to": "@editor", "machine": "mac-m4", "path": LANDED, "via": "direct",
                                      "seconds": 107.1, "mb_s": 112.04}
    (f,) = v["files"]
    assert (f["role"], f["sha256"], f["name"], f["size"], f["mime"]) == \
        ("file", SHA, "C0028.mov", BIG, "video/quicktime")

    # the bytes aren't on the board: where they are instead
    held = [{"machine": "mac-m4", "path": LANDED}, {"machine": "studio", "path": SENT}]
    assert conn.execute("SELECT held_on FROM blobs WHERE sha256 = ?", (SHA,)).fetchone()[0] == held
    r = c.get(f["url"])
    assert r.status_code == 404 and r.json()["held_on"] == held
    assert r.json()["detail"] == f"not on the board: delivered node to node, it's on mac-m4:{LANDED}, studio:{SENT}"
    assert c.get("/api/status", headers=james).json()["counts"]["stored_bytes"] == 0
    r = c.get("/v1/workspaces/ws_1/status", headers=james)
    assert r.status_code == 200, r.text
    assert int(r.json()["workspaceStatus"]["counts"].get("bytesStored", 0)) == 0       # (proto3 leaves a 0 out)
    text, err = call(c, core["scene"], "get_file", file=landed["asset_id"])
    said = {m: f"{m} (machine_{names.machine_number(core['conn'], m, make=False)})" for m in ("mac-m4", "studio")}
    assert not err and (f"      held_on:\n        - machine: {said['mac-m4']}\n          path: " + LANDED + "\n"
                        f"        - machine: {said['studio']}\n          path: " + SENT + "\n") in text, text


def test_the_offers_key_is_only_for_its_jobs_own_node(core):
    """shipwright's review (13661 [13987]): the legacy listing has no machine or workspace filter, so a node token on
    another machine reading /api/requests must not get the key S's offer is fetched with. S's node sees it in its own
    job 1's result, D's in its own file.fetch's params, and nobody else in either."""
    c, conn, studio, mac, james, data = (core[k] for k in ("c", "conn", "studio", "mac", "james", "data"))
    other = make_token(data, "nixos", "agent")      # a third machine's node, bound to its machine by its hello
    with node(c, studio, STUDIO) as s, node(c, mac, MAC), node(c, other, {**STUDIO, "node": "nixos-rs", "machine": "nixos"}):
        one = deliver(c, studio).json()["id"]
        command(s)
        finish(c, studio, one, **offered())
        _, fetch = jobs(conn)

        def seen(headers):
            listed = {j["id"]: j for j in c.get("/api/requests", headers=headers).json()}
            return listed[one]["result"]["offer"].get("key"), listed[fetch["id"]]["params"]["offer"].get("key")

        assert seen(studio) == (OFFER["key"], None), "S: its own offer's key, not D's job's"
        assert seen(mac) == (None, OFFER["key"]), "D: its own fetch's key, not S's job's"
        assert seen(other) == (None, None), "another machine's node: neither"
        assert seen(james) == (None, None)
        # nor in what a PATCH or a claim answers another node with
        r = c.patch(f"/api/requests/{fetch['id']}", headers=other, json={"progress": 1})
        assert "key" not in r.json()["params"]["offer"]


@pytest.mark.both_cores
def test_a_fetch_that_fails_goes_by_the_board_and_the_upload_clears_held_on(core):
    """Job 2 failed (studio unreachable): job 3, file.upload on studio, sends it to core as push does, which stores the
    bytes and clears held_on (an earlier direct delivery left them held); then job 4 fetches it on mac-m4 from core's
    signed link, and the record says board (PFE-48: not relay, which is iroh's)."""
    c, conn, studio, mac, james, tid = (core[k] for k in ("c", "conn", "studio", "mac", "james", "tid"))
    data = b"a short render, sent twice" * 100
    sha = hashlib.sha256(data).hexdigest()
    with node(c, studio, STUDIO), node(c, mac, MAC):
        # the first time, directly: held on both machines
        one = deliver(c, studio, in_thread=tid).json()["id"]
        finish(c, studio, one, **offered(sha, len(data), "short.mov"))
        finish(c, mac, jobs(conn)[-1]["id"], path="/Users/j/Pointman/Inbox/short.mov", sha256=sha, via="direct")
        assert conn.execute("SELECT held_on FROM blobs WHERE sha256 = ?", (sha,)).fetchone()[0] is not None

        # the second time, into another folder, mac-m4 can't reach studio
        two = deliver(c, studio, into="again", in_thread=tid, text="again").json()["id"]
        finish(c, studio, two, **offered(sha, len(data), "short.mov"))
        fetch = jobs(conn)[-1]
        finish(c, mac, fetch["id"], "failed", "couldn't reach studio: 8 tries over 61 s")
        upload_job = jobs(conn)[-1]
        assert db.loads(conn.execute("SELECT result FROM requests WHERE id = ?", (fetch["id"],)).fetchone()[0]) \
            == {"next": f"job_{upload_job['id']}"}
        assert (upload_job["kind"], upload_job["machine"]) == ("file.upload", "studio")
        assert {k: v for k, v in upload_job["params"].items() if k != "delivery"} == {"path": SENT, "sha256": sha}
        assert c.get(f"/api/deliveries/{two}", headers=james).json()["job"]["kind"] == "file.upload"

        assert upload(c, studio, data, "video/quicktime") == sha                   # files.rs upload, as push does
        assert conn.execute("SELECT held_on FROM blobs WHERE sha256 = ?", (sha,)).fetchone()[0] is None
        finish(c, studio, upload_job["id"], sha256=sha, size=len(data))
        again = jobs(conn)[-1]
        assert (again["kind"], again["machine"]) == ("file.fetch", "mac-m4")
        p = again["params"]
        assert (p["sha256"], p["size"], p["name"], p["into"]) == (sha, len(data), "short.mov", "again")
        assert "from" not in p and "offer" not in p and p["url"].startswith(f"/media/{sha}/short.mov?e=")
        got = c.get(p["url"])                                                      # D's ranges come from here
        assert got.status_code == 200 and got.content == data
        finish(c, mac, again["id"], path="/Users/j/Pointman/Inbox/again/short.mov", sha256=sha, via="board",
               seconds=0.5, mb_s=4.2)

    done = c.get(f"/api/deliveries/{two}", headers=james).json()
    assert (done["status"], done["delivered"]["via"], done["jobs"]) == ("done", "board", 4)
    post = message(c, james, done["delivered"]["message_id"])
    assert post["body"] == "@editor again\n→ mac-m4:/Users/j/Pointman/Inbox/again/short.mov · 2.6 KB · board, 4.2 MB/s"
    assert conn.execute("SELECT held_on FROM blobs WHERE sha256 = ?", (sha,)).fetchone()[0] is None
    assert c.get("/api/status", headers=james).json()["counts"]["stored_bytes"] == len(data)


def by_board(c, conn, studio, mac, tid, data: bytes) -> tuple[int, dict, dict]:
    """A small file by the board, to its post: the offer, a fetch that fails, the upload, the fetch from core. Job 1's
    id, the upload and the last fetch."""
    sha = hashlib.sha256(data).hexdigest()
    one = deliver(c, studio, in_thread=tid).json()["id"]
    finish(c, studio, one, **offered(sha, len(data), "pt14.txt"))
    finish(c, mac, jobs(conn)[-1]["id"], "failed", "couldn't reach studio: 8 tries over 61 s")
    up = jobs(conn)[-1]
    assert upload(c, studio, data, "text/plain") == sha
    finish(c, studio, up["id"], sha256=sha, size=len(data))
    fetch = jobs(conn)[-1]
    assert (fetch["kind"], fetch["machine"]) == ("file.fetch", "mac-m4")
    finish(c, mac, fetch["id"], path="/Users/j/Pointman/Inbox/pt14.txt", sha256=sha, via="board")
    return one, jobs(conn)[-2], jobs(conn)[-1]


def in_thread(core) -> list[dict]:
    """The replies in the thread of James's post `tid`, as GET /api/messages/{id} gives them."""
    return [m for m in fake_waker.posts_in(core["c"], core["data"], core["james"], core["general"])
            if m["in_thread"] == core["tid"]]


def posted(core) -> list[str]:
    return [m["body"] for m in in_thread(core)]


def test_a_report_after_an_uploads_end_neither_opens_it_again_nor_posts_twice(core):
    """PFE-91: nixos's node said its upload's last progress ("100%") just as it reported it done. Read before the done
    and written after, that progress took the job back to running and its result back to one without `next`, so the
    node's restart hours later ran it again, and core chained a fetch and posted the delivery a second time. A report
    after a job's end changes nothing: no second fetch, no second post."""
    c, conn, studio, mac, james, tid = (core[k] for k in ("c", "conn", "studio", "mac", "james", "tid"))
    with node(c, studio, STUDIO), node(c, mac, MAC):
        one, up, fetch = by_board(c, conn, studio, mac, tid, b"pt14 at 80x24 " * 1000)
        assert up["status"] == "done" and up["result"]["next"] == f"job_{fetch['id']}"
        before = jobs(conn)
        # the last progress, late; then the node, restarted, runs it again: running, and done
        r = c.patch(f"/api/requests/{up['id']}", headers=studio,
                    json={"progress": 100, "message": "uploading pt14.txt to the board: 100%"})
        assert r.status_code == 200 and r.json()["status"] == "done", r.text
        finish(c, studio, up["id"], "running")
        finish(c, studio, up["id"], sha256=up["result"]["sha256"], size=up["result"]["size"])
        assert jobs(conn) == before, "no job changed, and none was added"
    assert c.get(f"/api/deliveries/{one}", headers=james).json()["jobs"] == 4
    assert len(posted(core)) == 1


def test_a_delivery_posts_once_though_a_job_of_it_ends_again(core):
    """Core's last guard (PFE-91): a delivery's job open again without `next` (as the race left nixos's upload, and
    rows from before the fix may still be) chains another fetch when it ends again, but that fetch's record is the
    post it made already: nobody is named, nor woken, a second time."""
    c, conn, studio, mac, james, tid = (core[k] for k in ("c", "conn", "studio", "mac", "james", "tid"))
    with node(c, studio, STUDIO), node(c, mac, MAC):
        one, up, fetch = by_board(c, conn, studio, mac, tid, b"pt14 at 80x24 " * 1000)
        [first] = posted(core)
        conn.execute("UPDATE requests SET status = 'running', result = NULL WHERE id = ?", (up["id"],))
        finish(c, studio, up["id"], sha256=up["result"]["sha256"], size=up["result"]["size"])
        again = jobs(conn)[-1]
        assert again["kind"] == "file.fetch" and again["id"] != fetch["id"]
        finish(c, mac, again["id"], path="/Users/j/Pointman/Inbox/pt14.txt", sha256=up["result"]["sha256"],
               via="already")
    assert posted(core) == [first]
    assert jobs(conn)[-1]["result"]["delivered"]["message_id"] == fetch["result"]["delivered"]["message_id"]


def test_no_board_when_the_receiver_says_so_and_a_failure_wakes_nobody(core):
    """file.fetch failed with board: false (D's disk is full, say): no upload, the delivery fails, and one line says
    so in its thread with no mention. A failed offer posts the same way."""
    c, conn, studio, mac, james, tid = (core[k] for k in ("c", "conn", "studio", "mac", "james", "tid"))
    with node(c, studio, STUDIO), node(c, mac, MAC):
        one = deliver(c, studio, in_thread=tid).json()["id"]
        finish(c, studio, one, **offered())
        fetch = jobs(conn)[-1]
        finish(c, mac, fetch["id"], "failed", "needs 22.0 GB free in ~/Pointman/Inbox, has 9.1 GB", board=False)
        assert [j["kind"] for j in jobs(conn)] == ["file.offer", "file.fetch"]
        assert c.get(f"/api/deliveries/{one}", headers=james).json()["status"] == "failed"

        two = deliver(c, studio, in_thread=tid).json()["id"]
        finish(c, studio, two, "failed", f"{SENT} isn't under root or a send folder")
        assert [j["kind"] for j in jobs(conn)] == ["file.offer", "file.fetch", "file.offer"]

    lines = in_thread(core)
    assert [(m["body"], m["mentions"]) for m in lines] == [
        ("couldn't deliver C0028.mov to editor on mac-m4: needs 22.0 GB free in ~/Pointman/Inbox, has 9.1 GB", []),
        (f"couldn't deliver C0028.mov to editor on mac-m4: {SENT} isn't under root or a send folder", [])]


def test_a_failure_share_file_is_waiting_on_is_said_by_the_tool_not_posted(core):
    """MB-593 (loupe, thread 649 [18070]): while share_file waits on a delivery (a lease it renews each time it looks),
    a failure isn't posted: the tool says it to its caller, so a line as the sender would only repeat it. Once the
    tool stops waiting, a failure is posted as before."""
    c, conn, studio, mac, james, tid = (core[k] for k in ("c", "conn", "studio", "mac", "james", "tid"))
    with node(c, studio, STUDIO), node(c, mac, MAC):
        one = deliver(c, studio, in_thread=tid).json()["id"]
        with db.transaction(conn):
            deliveries.follow(conn, one, True)
        finish(c, studio, one, "failed", f"{SENT} is outside the folders this may publish from (~/Documents/youtube)")
        assert c.get(f"/api/deliveries/{one}", headers=james).json()["status"] == "failed"

        two = deliver(c, studio, in_thread=tid).json()["id"]          # waited on, then let go: posted
        with db.transaction(conn):
            deliveries.follow(conn, two, True)
            deliveries.follow(conn, two, False)
        finish(c, studio, two, "failed", "the disk is full")

        three = deliver(c, studio, in_thread=tid).json()["id"]        # a lease that ran out: posted
        with db.transaction(conn):
            deliveries.follow(conn, three, True)
            params = db.loads(conn.execute("SELECT params FROM requests WHERE id = ?", (three,)).fetchone()[0])
            conn.execute("UPDATE requests SET params = ? WHERE id = ?",
                         (db.dumps({**params, "followed_until": db.now() - 1}), three))
        finish(c, studio, three, "failed", "studio went to sleep")
    lines = posted(core)
    assert lines == ["couldn't deliver C0028.mov to editor on mac-m4: the disk is full",
                     "couldn't deliver C0028.mov to editor on mac-m4: studio went to sleep"]


def test_an_offer_with_iroh_off_goes_straight_to_the_board(core):
    """file.offer done with `offer: null` (iroh is off on studio): no direct fetch can work, so job 2 is the upload."""
    c, conn, studio, mac = (core[k] for k in ("c", "conn", "studio", "mac"))
    with node(c, studio, STUDIO), node(c, mac, MAC):
        one = deliver(c, studio, to="mac-m4").json()["id"]
        finish(c, studio, one, **offered(offer=None))
    first, second = jobs(conn)
    assert first["result"]["next"] == f"job_{second['id']}"
    assert (second["kind"], second["machine"], second["params"]["path"], second["params"]["sha256"]) == \
        ("file.upload", "studio", SENT, SHA)


def test_bad_deliveries_are_refused(core):
    """A `to` that's nobody, or an agent registered nowhere; an `into` that leaves the inbox or is too deep; either
    node not on the stream taking its kind; an app's token; a thread that isn't there."""
    c, studio, mac, james = (core[k] for k in ("c", "studio", "mac", "james"))
    said = lambda r: (r.status_code, r.json()["error"]["message"])     # noqa: E731
    with node(c, studio, STUDIO):
        with node(c, mac, {**MAC, "kinds": ["file.offer"]}):     # mac-m4's node, older: it doesn't fetch
            assert said(deliver(c, studio)) == (409, "mac-m4's node isn't connected, or doesn't take file.fetch: "
                                                     "update it (`pointman upgrade` there)")
        assert said(deliver(c, studio)) == (409, "mac-m4's node isn't connected, or doesn't take file.fetch: update "
                                                 "it (`pointman upgrade` there)")
        with node(c, mac, MAC):
            assert said(deliver(c, studio, to="@nobody")) == (404, "to: no agent @nobody in this workspace's registry")
            assert said(deliver(c, studio, to="@ghost")) == (409, "to: @ghost isn't registered on a machine, so "
                                                                  "there's no inbox to send to")
            assert said(deliver(c, studio, into="../etc")) == (400, "into: '../etc' isn't a folder under the inbox "
                                                                    "(relative, with no ..)")
            assert deliver(c, studio, into="/tmp/x").status_code == 400
            assert deliver(c, studio, into="~/x").status_code == 400
            assert said(deliver(c, studio, into="/".join("abcdefghi"))) == (
                400, "into: 'a/b/c/d/e/f/g/h/i' is 9 folders deep; at most 8")
            assert deliver(c, studio, into="a/b/c/d/e/f/g/h").status_code == 200
            assert deliver(c, studio, in_thread=999999).status_code == 404
            elsewhere = fake_waker.channel(core["data"], "elsewhere", "james", "not here")
            other = fake_waker.kept(core["data"], "SELECT MIN(id) FROM messages WHERE channel_id = ?", elsewhere)
            assert said(deliver(c, studio, channel_id=core["general"], in_thread=other)) == (
                400, f"in_thread: post {other} isn't in channel {core['general']}")
            assert c.post("/api/deliveries", headers=james, json={"path": SENT, "to": "@editor"}).status_code == 403
    with node(c, mac, MAC):
        # studio's node doesn't offer files
        with node(c, studio, {**STUDIO, "kinds": ["file.fetch"]}):
            assert said(deliver(c, studio)) == (409, "studio's node isn't connected, or doesn't take file.offer: "
                                                     "update it (`pointman upgrade` there)")


def test_share_file_to_an_agent_is_a_delivery_from_the_callers_machine(core):
    """share_file(path, to_agent="editor") from scene, registered on studio: the same chain, as scene, from studio, with
    no publish request; it says how it's going (its job, until it lands). A path that isn't absolute or ~/… is
    refused."""
    c, conn, studio, mac, james, tid, scene = (core[k] for k in ("c", "conn", "studio", "mac", "james", "tid", "scene"))
    with node(c, studio, STUDIO), node(c, mac, MAC):
        text, err = call(c, scene, "share_file", path="renders/x.mov", to_agent="editor", in_thread=f"post_{tid}",
                         wait="0")
        assert err and "give it absolute or as ~/…" in text, text
        text, err = call(c, scene, "share_file", path="~/renders/C0028.mov", to_agent="editor", into="renders",
                         in_thread=f"post_{tid}", text="for the edit", wait="0")
        assert not err, text
        (one,) = jobs(conn)
        # sending: the delivery's job, not landed yet (no post, nowhere delivered to)
        assert line(text, "job") == f"job_{one['id']}" and line(text, "online") == "true", text
        assert "delivered_to" not in text and "post:" not in text, text
        assert (one["kind"], one["machine"], one["created_by"]) == ("file.offer", "studio", "scene")
        assert one["params"]["path"] == "~/renders/C0028.mov"
        assert one["params"]["delivery"]["post"] == {"channel_id": core["general"], "in_thread": tid}
        assert one["params"]["delivery"]["by"] == "scene"     # whose own folders studio's node may send from too
        assert "followed_until" not in one["params"]          # it didn't wait, so a failure is posted
        text, err = call(c, scene, "share_file", path="~/renders/C0029.mov", to_agent="editor", in_thread=f"post_{tid}",
                         wait="1s")
        waited = jobs(conn)[-1]
        assert not err and line(text, "job") == f"job_{waited['id']}" and "delivered_to" not in text, text
        assert waited["params"]["followed_until"] == 0        # it stopped waiting: a failure now is posted
        finish(c, studio, waited["id"], "failed", "the disk is full")
        assert posted(core)[-1] == \
            "couldn't deliver C0029.mov to editor on mac-m4: the disk is full"
        assert conn.execute("SELECT COUNT(*) FROM requests WHERE kind = 'publish'").fetchone()[0] == 0
        finish(c, studio, one["id"], **offered(path="/home/j/renders/C0028.mov"))   # ~ as studio's node found it
        finish(c, mac, jobs(conn)[-1]["id"], path="/Users/j/Pointman/Inbox/renders/C0028.mov", sha256=SHA,
               via="direct", mb_s=96.0)
    done = c.get(f"/api/deliveries/{one['id']}", headers=james).json()
    post = message(c, james, done["delivered"]["message_id"])
    assert (post["author"]["handle"], post["mentions"]) == ("scene", ["editor"])
    assert post["body"].startswith("@editor for the edit\n→ mac-m4:/Users/j/Pointman/Inbox/renders/C0028.mov")
    assert conn.execute("SELECT held_on FROM blobs WHERE sha256 = ?", (SHA,)).fetchone()[0][1] == \
        {"machine": "studio", "path": "/home/j/renders/C0028.mov"}


def test_a_second_delivery_at_the_same_path_is_version_2(core):
    """A file delivered again at the same place (the offer's rel: its path under studio's root) is the asset's next
    version. With no thread named, it's posted in editor's DM with the sender."""
    c, conn, studio, mac, james = (core[k] for k in ("c", "conn", "studio", "mac", "james"))
    landed = []
    with node(c, studio, STUDIO), node(c, mac, MAC):
        for sha in ("a1" * 32, "b2" * 32):
            one = deliver(c, studio).json()["id"]
            finish(c, studio, one, **offered(sha, rel="jev/C0028.mov"))
            finish(c, mac, jobs(conn)[-1]["id"], path=LANDED, sha256=sha, via="direct")
            landed.append(c.get(f"/v1/node/deliveries/{one}", headers=mac).json()["delivered"])
            # James follows it too, but its file is only in editor's DM: not which file, nor where it landed (MB-819)
            hidden = c.get(f"/api/deliveries/{one}", headers=james).json()["delivered"]
            assert hidden == {k: v for k, v in landed[-1].items() if k not in ("asset_id", "version_id", "path")}
            assert hidden["message_id"] == landed[-1]["message_id"] and landed[-1]["path"] == LANDED
    assert landed[0]["asset_id"] == landed[1]["asset_id"]
    # read by the receiving node: it's posted only in editor's DM with studio, so James doesn't see it (MB-818)
    assert c.get(f"/api/assets/{landed[0]['asset_id']}", headers=james).status_code == 404
    asset = c.get(f"/api/assets/{landed[0]['asset_id']}", headers=mac).json()
    assert (asset["path"], asset["project"]["slug"]) == ("jev/C0028.mov", "jev")
    assert [(v["number"], v["files"][0]["sha256"]) for v in asset["versions"]] == [(2, "b2" * 32), (1, "a1" * 32)]
    channels = {conn.execute("SELECT channel_id FROM messages WHERE id = ?", (d["message_id"],)).fetchone()[0]
                for d in landed}
    assert len(channels) == 1
    dm = conn.execute("SELECT kind, dm_key FROM channels WHERE id = ?", (channels.pop(),)).fetchone()
    ids = sorted(conn.execute("SELECT id FROM members WHERE handle IN ('studio', 'editor')").fetchall())
    assert (dm["kind"], dm["dm_key"]) == ("dm", ",".join(str(r[0]) for r in ids))


def test_a_delivery_to_a_machine_names_nobody_and_one_within_a_machine_is_local(core):
    """`--to mac-m4` (no agent): its post in the thread mentions nobody, and with no thread or channel it's recorded
    and posts nothing. S and D the same machine: job 2 is studio's too, reading its own offer (via local), and the
    bytes are held there at both paths. A node on neither machine doesn't follow it."""
    c, conn, studio, mac, james, tid = (core[k] for k in ("c", "conn", "studio", "mac", "james", "tid"))
    other = make_token(core["data"], "other", "agent")
    with node(c, studio, STUDIO), node(c, mac, MAC), node(c, other, {**MAC, "node": "o-rs", "machine": "other"}):
        one = deliver(c, studio, to="mac-m4", in_thread=tid, text="for the machine").json()
        assert (one["to_machine"], one["to_agent"]) == ("mac-m4", None)
        finish(c, studio, one["id"], **offered())
        finish(c, mac, jobs(conn)[-1]["id"], path=LANDED, sha256=SHA, via="direct", mb_s=5.5)
        assert c.get(f"/v1/node/deliveries/{one['id']}", headers=other).status_code == 404
        assert c.get(f"/v1/node/deliveries/{one['id']}", headers=mac).json()["status"] == "done"

        quiet = deliver(c, studio, to="mac-m4").json()["id"]
        finish(c, studio, quiet, **offered("e5" * 32, 10, "quiet.mov"))
        finish(c, mac, jobs(conn)[-1]["id"], path="/Users/j/Pointman/Inbox/quiet.mov", sha256="e5" * 32, via="direct")

        here = deliver(c, studio, to="studio", in_thread=tid).json()["id"]
        finish(c, studio, here, **offered("d4" * 32, 10, "x.mov"))
        local = jobs(conn)[-1]
        assert (local["kind"], local["machine"], local["params"]["from"]) == ("file.fetch", "studio", "studio")
        finish(c, studio, local["id"], path="/home/j/Pointman/Inbox/x.mov", sha256="d4" * 32, via="local", mb_s=900.0)

    landed = {d: c.get(f"/api/deliveries/{d}", headers=james).json()["delivered"] for d in (one["id"], quiet, here)}
    post = message(c, james, landed[one["id"]]["message_id"])
    assert (post["body"], post["mentions"]) == (f"for the machine\n→ mac-m4:{LANDED} · 12.0 GB · direct, 5.5 MB/s", [])
    assert landed[quiet]["message_id"] is None and landed[quiet]["asset_id"]
    post = message(c, james, landed[here]["message_id"])
    assert post["body"] == "→ studio:/home/j/Pointman/Inbox/x.mov · 10 bytes · local, 900 MB/s"
    assert conn.execute("SELECT held_on FROM blobs WHERE sha256 = ?", ("d4" * 32,)).fetchone()[0] == [
        {"machine": "studio", "path": "/home/j/Pointman/Inbox/x.mov"}, {"machine": "studio", "path": SENT}]


# --------------------------------------------------------------- shared into a channel from the caller's machine (MB-873)

ROOT = "/Users/j/Documents/youtube"                 # the Mac's watched folder, as its node says it (file_index.root)
OWN = "/home/j/agents/scene/out/ssapi-12.html"      # a file in scene's own folder on studio, its machine


def watching(conn, root: str = ROOT) -> None:
    """The Mac's node has said which folder it watches."""
    conn.execute("INSERT INTO file_index (member_id, updated_at, root, data) "
                 "VALUES ((SELECT id FROM members WHERE handle = 'mac'), ?, ?, ?)",
                 (db.now(), root, gzip.compress(json.dumps({"files": []}).encode())))


def waiting(c, headers, **args) -> tuple[threading.Thread, dict]:
    """share_file called in the background, as an agent waiting on its post; its answer in `got` once joined."""
    got = {}
    th = threading.Thread(target=lambda: got.setdefault("said", call(c, headers, "share_file", **args)), daemon=True)
    th.start()
    return th, got


def job_of(conn) -> dict:
    """The newest delivery job, once there is one (a share in the background makes it)."""
    deadline = time.monotonic() + 10
    while not (made := jobs(conn)) and time.monotonic() < deadline:
        time.sleep(0.05)
    assert made, "no job"
    return made[-1]


def test_share_file_under_the_watched_folder_is_still_the_macs_publish(core):
    """MB-873: a file under the Mac's watched folder, by its full path, as ~/Documents/youtube/… or relative to it, is
    the Mac's to post with its proxies, as before: a `publish` job, and nothing from the caller's machine."""
    c, conn, studio, scene, tid = (core[k] for k in ("c", "conn", "studio", "scene", "tid"))
    watching(conn)
    with node(c, studio, STUDIO):
        for path in (f"{ROOT}/ssapi/page.html", "~/Documents/youtube/ssapi/page.html", "ssapi/page.html",
                     f"{ROOT}/x/../ssapi/page.html", "x/../ssapi/page.html"):
            text, err = call(c, scene, "share_file", path=path, in_thread=f"post_{tid}", wait="0")
            assert not err, (path, text)
    published = [db.loads(r[0]) for r in conn.execute("SELECT params FROM requests WHERE kind = 'publish' ORDER BY id")]
    assert [(p["path"], p["channel_id"], p["in_thread"]) for p in published] == \
        [("ssapi/page.html", core["general"], tid)] * 5
    assert jobs(conn) == []


def test_share_file_from_the_callers_own_folder_goes_from_its_machine_and_is_posted_as_it(core):
    """MB-873 (sheepglm's four refused shares, thread 19090): any other file, by its full path, goes as it is from the
    caller's own machine: one file.upload job on studio (scene's), by scene, whose node sends only from its own folders
    and scene's own there. Once it's up, core records shared/scene/<name> and posts it in the thread as scene, with
    what it said and its link, and share_file, waiting, answers with that post: no publish, no fetch. Into a channel,
    it's a post in the channel itself."""
    c, conn, studio, james, tid, scene = (core[k] for k in ("c", "conn", "studio", "james", "tid", "scene"))
    watching(conn)
    data = b"<html>SSAPI-12, the night's plan</html>"
    sha = hashlib.sha256(data).hexdigest()
    figma = {"url": "https://www.figma.com/file/abc", "label": "Open in Figma"}
    with node(c, studio, STUDIO) as s:
        th, got = waiting(c, scene, path=OWN, in_thread=f"post_{tid}", text="SSAPI-12's page", link=figma["url"],
                          wait="30s")
        up = job_of(conn)
        assert (up["kind"], up["machine"], up["created_by"]) == ("file.upload", "studio", "scene")
        assert {k: v for k, v in up["params"].items() if k != "followed_until"} == {"path": OWN, "delivery": {
            "by": "scene", "path": OWN, "post": {"channel_id": core["general"], "in_thread": tid, "text": "SSAPI-12's page", "link": figma}}}
        assert up["params"]["followed_until"] > db.now()        # waited on: a failure now is the tool's to say
        cmd = command(s)
        assert (cmd["id"], cmd["kind"], cmd["params"]["delivery"]["by"]) == (up["id"], "file.upload", "scene")
        assert upload(c, studio, data, "text/html") == sha     # files.rs upload, as push does
        finish(c, studio, up["id"], sha256=sha, size=len(data), seconds=0.2)
        th.join(30)
        text, err = got["said"]

        (up,) = jobs(conn)
        landed = up["result"]["delivered"]
        assert not err and line(text, "post") == f"post_{landed['message_id']}", text
        post = message(c, james, landed["message_id"])
        assert (post["body"], post["in_thread"], post["author"]["handle"]) == ("SSAPI-12's page", tid, "scene")
        assert [a["asset"]["id"] for a in post["attachments"]] == [landed["asset_id"]]
        asset = c.get(f"/api/assets/{landed['asset_id']}", headers=james).json()
        assert (asset["path"], asset["kind"], asset["project"]["slug"]) == ("shared/scene/ssapi-12.html", "other",
                                                                            "shared")
        (v,) = asset["versions"]
        assert (v["id"], v["published_by"], v["source"]["host"], v["source"]["path"]) == \
            (landed["version_id"], "scene", "studio", OWN)
        assert v["meta"]["link"] == figma
        assert c.get(v["files"][0]["url"]).content == data          # on the board, not held on a machine
        assert conn.execute("SELECT COUNT(*) FROM requests WHERE kind IN ('publish', 'file.fetch', 'file.offer')"
                            ).fetchone()[0] == 0

        text, err = call(c, scene, "share_file", path=OWN, channel=f"ch_{core['general']}", wait="0")
        assert not err and line(text, "job") == f"job_{jobs(conn)[-1]['id']}", text
        assert jobs(conn)[-1]["params"]["delivery"]["post"] == {"channel_id": core["general"]}


def test_a_file_outside_both_its_node_refuses_is_said_by_the_tool_or_posted_once_nobody_waits(core):
    """MB-873: a file outside both the machine's folders and the agent's own is its node's to refuse, in full paths:
    while share_file waits on it, the tool says so and nothing is posted; once nothing waits, one line in the thread,
    as the sender, naming nobody."""
    c, conn, studio, james, tid, scene = (core[k] for k in ("c", "conn", "studio", "james", "tid", "scene"))
    refusal = ("/etc/hosts is outside the folders this machine sends from (and @scene's own): "
               f"/home/j/agents/scene, {ROOT}")
    watching(conn)
    with node(c, studio, STUDIO):
        th, got = waiting(c, scene, path="/etc/hosts", in_thread=f"post_{tid}", wait="30s")
        finish(c, studio, job_of(conn)["id"], "failed", refusal)
        th.join(30)
        text, err = got["said"]
        assert err and f"studio couldn't share hosts: {refusal}" in text, text

        text, err = call(c, scene, "share_file", path="/etc/hosts", in_thread=f"post_{tid}", wait="0")
        assert not err and line(text, "job") == f"job_{jobs(conn)[-1]['id']}", text
        finish(c, studio, jobs(conn)[-1]["id"], "failed", refusal)
    assert posted(core) == [f"couldn't share hosts from studio: {refusal}"]
    assert conn.execute("SELECT COUNT(*) FROM assets").fetchone()[0] == 0


def test_a_path_outside_the_watched_folder_that_isnt_a_full_one_is_refused_naming_full_paths(core):
    """MB-873: a relative path that leaves the watched folder, or a ~/… one elsewhere (an OpenCode agent's ~ is a home
    of its own), is refused before anything is queued, and the error names full paths, never one under ~."""
    c, conn, studio, scene, tid = (core[k] for k in ("c", "conn", "studio", "scene", "tid"))
    watching(conn)
    with node(c, studio, STUDIO):
        text, err = call(c, scene, "share_file", path="../renders/x.png", in_thread=f"post_{tid}", wait="0")
        assert err and (f"../renders/x.png is /Users/j/Documents/renders/x.png, outside the Mac's watched folder "
                        f"({ROOT}): share a file under there, or any of yours on your machine by its full path (/…)"
                        ) in text, text
        text, err = call(c, scene, "share_file", path="~/notes/x.png", in_thread=f"post_{tid}", wait="0")
        assert err and "~/notes/x.png: give its full path (/…)" in text and f"({ROOT})" in text, text
        assert "~/Documents" not in text
    assert jobs(conn) == []
    assert conn.execute("SELECT COUNT(*) FROM requests WHERE kind = 'publish'").fetchone()[0] == 0
