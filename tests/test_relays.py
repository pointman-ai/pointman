"""Our iroh relays (relays.py; PFE-33, PFE-39, thread 13661 [14107], [14340]): a node's endpoint registers for its
machine and an app's for its device as each asks for the relay list. Core records it, passes it up to api.pointman.ai's
registry with its own cloud token and answers with the cloud's list; the relays ask the cloud whom to let through. Here
core's calls reach a real cloud (its app, on its own database), so both halves are under test together."""

import io
import json
import urllib.error
from urllib.parse import urlsplit

import pytest
from fastapi.testclient import TestClient

from messageboard.cloud.relays import core_token
from messageboard.server import db, relays, settings
from messageboard.server.app import create_app
from messageboard.server.v1.common import decode
from tests.test_cloud import cloud_db, make_cloud  # noqa: F401 (fixtures)
from tests.test_node_sessions import node
from tests.test_panes_per_device import app_token
from tests.test_server import make_token
from tests.test_terminals import device_key

STUDIO = {"t": "hello", "protocol": 2, "node": "studio-rs", "machine": "studio", "version": "0.1.0", "kinds": []}
SIN = "https://sin1.relay.pointman.network"
NODE_ID, APP_ID, CELL_ID, STRANGER = "5e" * 32, "a7" * 32, "c3" * 32, "99" * 32
SECRET = "cells-secret-for-tests-0123456789"
ACCESS = "relays-access-token-0123456789"
REGISTER = "/v1/workspaces/ws_1/relays:register"


class Answer:
    def __init__(self, body: bytes):
        self.body = body

    def __enter__(self):
        return self

    def __exit__(self, *a):
        return False

    def read(self, n: int = -1) -> bytes:
        return self.body


@pytest.fixture
def cloud(make_cloud):  # noqa: F811
    c = make_cloud(cells_secret=SECRET, relay_access_token=ACCESS, relay_urls=(SIN,))
    for name, by in (("james", "adopted"), ("anaco", "user_ana")):
        assert c.store.claim(name, f"https://{name}.pointman.network", by) is None
        c.store.set(name, state="ready")
    return c


@pytest.fixture
def core(tmp_path, monkeypatch, cloud):
    """James's core, its calls to api.pointman.ai going to `cloud` (urlopen, as relays.py makes them)."""
    calls: list[tuple[str, str]] = []

    def urlopen(req, timeout):
        u = urlsplit(req.full_url)
        assert u.scheme == "https" and u.netloc == "api.pointman.ai", req.full_url
        calls.append((req.get_method(), u.path))
        r = cloud.client.request(req.get_method(), u.path, content=req.data, headers=dict(req.header_items()))
        if r.status_code >= 400:
            raise urllib.error.HTTPError(req.full_url, r.status_code, r.text, r.headers, io.BytesIO(r.content))
        return Answer(r.content)

    monkeypatch.setattr(relays.urllib.request, "urlopen", urlopen)
    monkeypatch.setattr(relays, "_last", {"relays": None, "at": 0.0})
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_STREAM", "1")
    monkeypatch.setenv("MB_CLOUD_TOKEN", core_token(SECRET, "james"))
    monkeypatch.delenv("MB_CLOUD_URL", raising=False)
    with TestClient(create_app(tmp_path)) as c:
        studio = make_token(tmp_path, "studio", "agent")             # a node's token
        james = make_token(tmp_path, "james", "admin")               # the CLI: an app with no device
        mac = app_token(tmp_path, "james", "Mac")
        r = c.post("/v1/me/devices", headers=mac,
                   json={"device": {"name": "James's Mac", "key": device_key()[1], "kind": "KIND_DESKTOP"}})
        assert r.status_code == 201, r.text
        conn = db.connect(tmp_path / "board.db")
        mac_id = decode("device", r.json()["device"]["id"]["value"])
        yield {"c": c, "conn": conn, "studio": studio, "james": james, "mac": mac, "mac_id": mac_id, "calls": calls,
               "cloud": cloud}
        conn.close()


def rows(conn) -> list[dict]:
    return [dict(r) for r in conn.execute("SELECT e.endpoint_id, e.workspace_id, mc.name AS machine, e.device_id "
                                          "FROM iroh_endpoints e LEFT JOIN machines mc ON mc.id = e.machine_id "
                                          "ORDER BY e.endpoint_id")]


def in_cloud(cloud) -> list[dict]:
    with cloud.store.connect() as c:
        return c.execute("SELECT endpoint_id, core, kind, owner FROM relay_endpoints ORDER BY endpoint_id").fetchall()


def may_relay(cloud, endpoint_id: str) -> str:
    """What the cloud tells a relay (iroh-relay's access.http, as it asks) about `endpoint_id`."""
    r = cloud.client.post("/v1/relay/access", headers={"X-Iroh-NodeId": endpoint_id, "Authorization": f"Bearer {ACCESS}"})
    assert r.status_code == 200, r.text
    return r.text


def test_a_node_registers_for_its_machine_and_gets_the_cloud_s_relays(core):
    c, conn, studio, cloud = core["c"], core["conn"], core["studio"], core["cloud"]
    # a token that hasn't said which machine it's on yet has none to register for
    r = c.post("/v1/node/relays", headers=studio, json={"endpoint_id": NODE_ID})
    assert r.status_code == 409, r.text
    assert core["calls"] == [], "nothing goes up for it"
    with node(c, studio, STUDIO):
        r = c.post("/v1/node/relays", headers=studio, json={"endpoint_id": NODE_ID})
        assert r.status_code == 200, r.text
        assert r.json() == {"relays": [{"url": SIN + "/", "quic_port": 7842}]}, "the cloud's list"
        assert core["calls"] == [("POST", "/v1/relay/endpoints")]
        assert rows(conn) == [{"endpoint_id": NODE_ID, "workspace_id": 1, "machine": "studio", "device_id": None}]
        assert in_cloud(cloud) == [{"endpoint_id": NODE_ID, "core": "james", "kind": "machine", "owner": "studio"}]
        # not an endpoint ID: refused here, nothing passed up
        for bad in ("5E" * 32, "5e" * 31, "z" * 64):
            assert c.post("/v1/node/relays", headers=studio, json={"endpoint_id": bad}).status_code in (400, 422)
        # an app's token isn't a node's
        assert c.post("/v1/node/relays", headers=core["mac"], json={"endpoint_id": APP_ID}).status_code == 403
        assert len(core["calls"]) == 1 and len(in_cloud(cloud)) == 1


def test_an_app_registers_for_its_device_and_only_a_device_can(core):
    c, conn, cloud = core["c"], core["conn"], core["cloud"]
    r = c.post(REGISTER, headers=core["mac"], json={"endpointId": APP_ID})
    assert r.status_code == 200, r.text
    assert r.json() == {"relays": [{"url": SIN + "/", "quicPort": 7842}]}
    assert rows(conn) == [{"endpoint_id": APP_ID, "workspace_id": 1, "machine": None, "device_id": core["mac_id"]}]
    assert in_cloud(cloud) == [{"endpoint_id": APP_ID, "core": "james", "kind": "device", "owner": str(core["mac_id"])}]
    # an app with no device (the CLI), and a node, are refused here
    r = c.post(REGISTER, headers=core["james"], json={"endpointId": "11" * 32})
    assert r.status_code == 403 and "pair the app" in r.text, r.text
    r = c.post(REGISTER, headers=core["studio"], json={"endpointId": "11" * 32})
    assert r.status_code == 403, r.text
    assert c.post(REGISTER, headers=core["mac"], json={"endpointId": "x"}).status_code == 422
    assert len(rows(conn)) == 1 and len(in_cloud(cloud)) == 1


def test_a_cell_s_node_and_james_s_both_get_through_and_a_stranger_doesn_t(core, monkeypatch):
    """PFE-39's done-when: a node on James's core and one on a cell's core (anaco's, with its own token) both pass
    the relays' check, which asks the cloud; an ID no core passed up is refused. Core no longer answers the check."""
    c, studio, cloud = core["c"], core["studio"], core["cloud"]
    with node(c, studio, STUDIO):
        assert c.post("/v1/node/relays", headers=studio, json={"endpoint_id": NODE_ID}).status_code == 200
        monkeypatch.setenv("MB_CLOUD_TOKEN", core_token(SECRET, "anaco"))      # the cell's core, as it would call
        assert c.post("/v1/node/relays", headers=studio, json={"endpoint_id": CELL_ID}).status_code == 200
    assert {(r["endpoint_id"], r["core"]) for r in in_cloud(cloud)} == {(NODE_ID, "james"), (CELL_ID, "anaco")}
    assert may_relay(cloud, NODE_ID) == "true" and may_relay(cloud, CELL_ID) == "true"
    assert may_relay(cloud, STRANGER) == "false"
    # the relays ask the cloud now: core's own check is gone
    r = c.post("/v1/relay/access", headers={"X-Iroh-NodeId": NODE_ID, "Authorization": f"Bearer {ACCESS}"})
    assert r.status_code in (404, 405), r.text


def test_without_a_cloud_token_a_core_has_no_relays(core, monkeypatch):
    """A self-hosted core isn't on our relays: its nodes and apps get none, and go direct; nothing goes to the cloud."""
    c, studio = core["c"], core["studio"]
    monkeypatch.delenv("MB_CLOUD_TOKEN")
    with node(c, studio, STUDIO):
        r = c.post("/v1/node/relays", headers=studio, json={"endpoint_id": NODE_ID})
        assert (r.status_code, r.json()) == (200, {"relays": []})
    r = c.post(REGISTER, headers=core["mac"], json={"endpointId": APP_ID})
    assert (r.status_code, r.json()) == (200, {}), r.text                    # no relays (proto3 JSON leaves [] out)
    assert core["calls"] == [] and in_cloud(core["cloud"]) == []
    assert len(rows(core["conn"])) == 2, "still recorded here"


def test_a_cloud_that_refuses_or_doesn_t_answer_is_said(core, monkeypatch):
    c, studio = core["c"], core["studio"]
    monkeypatch.setenv("MB_CLOUD_TOKEN", core_token("another-secret", "james"))
    with node(c, studio, STUDIO):
        r = c.post("/v1/node/relays", headers=studio, json={"endpoint_id": NODE_ID})
        assert r.status_code == 502 and "doesn't take this core's token (MB_CLOUD_TOKEN)" in r.text, r.text
        r = c.post(REGISTER, headers=core["mac"], json={"endpointId": APP_ID})
        assert r.status_code == 502 and r.json()["error"]["code"] == "upstream", r.text

        def down(req, timeout):
            raise urllib.error.URLError("connection refused")
        monkeypatch.setattr(relays.urllib.request, "urlopen", down)
        r = c.post("/v1/node/relays", headers=studio, json={"endpoint_id": NODE_ID})
        assert r.status_code == 502 and "api.pointman.ai) didn't answer (connection refused)" in r.text, r.text
    assert in_cloud(core["cloud"]) == []


def test_the_cloud_s_list_is_passed_on_as_relays_take_it(monkeypatch):
    """Whatever the cloud answers, nodes and apps get https URLs, each with a port or none."""
    monkeypatch.setenv("MB_CLOUD_TOKEN", "james.x")
    monkeypatch.setattr(relays, "_last", {"relays": None, "at": 0.0})
    answers = iter([{"relays": [{"url": SIN + "/", "quic_port": None}, {"url": "http://plain.example/", "quic_port": 1},
                                {"url": "https://x.example/", "quic_port": "7842"}, "nope", {"quic_port": 1}]},
                    {"relays": "nope"}, ["nope"]])
    monkeypatch.setattr(relays.urllib.request, "urlopen", lambda req, timeout: Answer(json.dumps(next(answers)).encode()))
    assert relays.passed_up(NODE_ID, machine="studio") == [{"url": SIN + "/", "quic_port": None}]
    assert relays.passed_up(NODE_ID, machine="studio") == []
    assert relays.passed_up(NODE_ID, machine="studio") == []


def test_only_a_few_endpoints_a_machine_here(core):
    conn = core["conn"]
    relays.register(conn, NODE_ID, 1, machine="studio")
    # the same endpoint moving to a device is that device's now
    relays.register(conn, NODE_ID, 1, device_id=core["mac_id"])
    assert rows(conn)[0]["machine"] is None and rows(conn)[0]["device_id"] == core["mac_id"]
    # past MOST_EACH, a machine's oldest go
    ids = [f"{i:02x}" * 32 for i in range(relays.MOST_EACH + 2)]
    for n, e in enumerate(ids):
        relays.register(conn, e, 1, machine="studio")
        conn.execute("UPDATE iroh_endpoints SET seen_at = ? WHERE endpoint_id = ?", (1000.0 + n, e))
    kept = {r["endpoint_id"] for r in rows(conn) if r["machine"] == "studio"}
    assert kept == set(ids[-relays.MOST_EACH:]), "the newest stay"
    with pytest.raises(relays.Refused):
        relays.register(conn, NODE_ID, 1)
    with pytest.raises(relays.Refused):
        relays.register(conn, "not hex", 1, machine="studio")


def test_the_watch_s_list_is_the_cloud_s_asked_again_hourly(core, monkeypatch):
    """A core with RELAY_WATCH looks at the relays the cloud lists: the list from its last pass-up, or asked for
    (`GET /v1/relay/list`) once it's LIST_AGE old; while the cloud doesn't answer, the one it had."""
    now = [5000.0]
    monkeypatch.setattr(relays.time, "monotonic", lambda: now[0])
    assert relays.current() == [{"url": SIN + "/", "quic_port": 7842}]
    assert core["calls"] == [("GET", "/v1/relay/list")]
    assert relays.current() and len(core["calls"]) == 1, "fresh: not asked again"
    now[0] += relays.LIST_AGE + 1
    real = relays.urllib.request.urlopen

    def down(req, timeout):
        raise urllib.error.URLError("timed out")
    monkeypatch.setattr(relays.urllib.request, "urlopen", down)
    assert relays.current() == [{"url": SIN + "/", "quic_port": 7842}], "the one it had"
    monkeypatch.setattr(relays.urllib.request, "urlopen", real)
    assert relays.current() and core["calls"][-1] == ("GET", "/v1/relay/list")


def test_a_relay_down_is_on_needs_you_for_whoever_runs_core_until_it_answers(core):
    """PFE-32's alert: core looks at each relay's /healthz; down for DOWN_AFTER looks in a row, a Needs you record for
    the person who runs core (once), cleared at its first good look, a record left from before a restart too."""
    conn = core["conn"]
    listed = [{"url": SIN + "/", "quic_port": 7842}, {"url": "https://ash1.relay.pointman.network/", "quic_port": 7842}]
    down: set[str] = set()
    looked: list[str] = []

    def looker(url: str) -> str | None:
        looked.append(url)
        return "/healthz didn't answer (timed out)" if url == SIN + "/" and SIN in down else None

    watch = relays.Watch(looker=looker, clock=lambda: 1792370000.0)
    records = lambda: [dict(r) for r in conn.execute(  # noqa: E731
        "SELECT id, state, title, msg, members FROM needs_records WHERE starts_with(id, 'core/relays/')")]
    assert watch.once(conn, listed) == [] and records() == []
    assert looked == [SIN + "/", "https://ash1.relay.pointman.network/"]
    down.add(SIN)
    for _ in range(relays.DOWN_AFTER - 1):
        assert watch.once(conn, listed) == [] and records() == [], "not on the first look or two"
    assert watch.once(conn, listed) == ["sin1.relay.pointman.network is down: /healthz didn't answer (timed out)"]
    [rec] = records()
    james = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    assert rec["id"] == "core/relays/sin1.relay.pointman.network" and rec["state"] == "error"
    assert rec["title"] == "Relay sin1.relay.pointman.network is down" and "since 00:33 UTC" in rec["msg"]
    assert json.loads(rec["members"]) == [james]
    assert watch.once(conn, listed) == [] and len(records()) == 1, "said once"
    down.clear()
    assert watch.once(conn, listed) == ["sin1.relay.pointman.network is back"] and records() == []
    # a record left from before a restart goes at a new watch's first good look
    down.add(SIN)
    for _ in range(relays.DOWN_AFTER):
        watch.once(conn, listed)
    assert len(records()) == 1
    down.clear()
    assert relays.Watch(looker=looker).once(conn, listed) == ["sin1.relay.pointman.network is back"] and records() == []


def test_a_look_says_what_was_wrong(monkeypatch):
    monkeypatch.setattr(relays.urllib.request, "urlopen", lambda url, timeout: Answer(b'{"status":"ok"}'))
    assert relays.look("https://x.example/") is None
    monkeypatch.setattr(relays.urllib.request, "urlopen", lambda url, timeout: Answer(b'{"status":"draining"}'))
    assert "draining" in relays.look("https://x.example/")

    def refused(url, timeout):
        raise relays.urllib.error.URLError("connection refused")
    monkeypatch.setattr(relays.urllib.request, "urlopen", refused)
    assert relays.look("https://x.example/") == "/healthz didn't answer (connection refused)"


def report(cloud, relay: str, sent: int):
    """A relay's counters as usage.sh reports them (its bytes received aren't what's billed)."""
    r = cloud.client.post("/v1/relay/usage", headers={"Authorization": f"Bearer {ACCESS}"},
                          json={"relay": relay, "sent": sent, "recv": 0})
    assert r.status_code == 200, r.text


def test_the_relays_bytes_past_their_alerts_are_on_needs_you_until_back_under(core, monkeypatch):
    """PFE-41: core reads the relays' bytes from the cloud hourly. Sent across every relay past RELAY_DAY_ALERT_GB today
    or RELAY_MONTH_ALERT_GB this month, a Needs you record `core/relays/bytes` for whoever runs core, saying how much,
    from which relay and since when; put again only when what's past changes, and cleared when nothing is (a new day,
    a new month), a record left from before a restart too."""
    conn, cloud = core["conn"], core["cloud"]
    monkeypatch.delenv("MB_RELAY_MONTH_ALERT_GB", raising=False)
    monkeypatch.delenv("MB_RELAY_DAY_ALERT_GB", raising=False)
    sin, ash = "sin1.relay.pointman.network", "ash1.relay.pointman.network"
    for relay in (sin, ash):
        report(cloud, relay, 0)                                  # where each one's counting starts
    report(cloud, sin, 60 * relays.GB)
    report(cloud, ash, 30 * relays.GB)
    clock = [1792370000.0]                                       # 19 Oct 2026 00:33 UTC
    watch = relays.Watch(clock=lambda: clock[0])
    records = lambda: [dict(r) for r in conn.execute(  # noqa: E731
        "SELECT id, state, title, msg, members FROM needs_records WHERE id = 'core/relays/bytes'")]
    assert watch.bytes_once(conn) == [] and records() == [], "90 GB today: under 100"
    assert core["calls"][-1] == ("GET", "/v1/relay/usage")
    # past 100 GB today; not read again within the hour
    report(cloud, sin, 120 * relays.GB)
    calls = len(core["calls"])
    clock[0] += relays.USAGE_EVERY - 1
    assert watch.bytes_once(conn) == [] and len(core["calls"]) == calls, "read hourly"
    clock[0] += 1
    assert watch.bytes_once(conn) == ["Our relays sent 150 GB today"]
    [rec] = records()
    james = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    assert rec["state"] == "error" and json.loads(rec["members"]) == [james]
    assert rec["msg"].startswith("150 GB sent today (UTC), past RELAY_DAY_ALERT_GB (100 GB) since 19 Oct 01:33 UTC: "
                                 f"{sin} 120 GB, {ash} 30 GB."), rec["msg"]
    assert "docs/dev/relays.md" in rec["msg"]
    # more, still only today's: said once
    report(cloud, ash, 50 * relays.GB)
    clock[0] += relays.USAGE_EVERY
    assert watch.bytes_once(conn) == [] and records() == [rec]
    # the month's past too (its alert set lower here): put again, with both
    monkeypatch.setenv("MB_RELAY_MONTH_ALERT_GB", "150")
    clock[0] += relays.USAGE_EVERY
    assert watch.bytes_once(conn) == ["Our relays sent 170 GB this month, 170 GB today"]
    [rec] = records()
    assert "170 GB sent this month (UTC, counted from " in rec["msg"] and "past RELAY_MONTH_ALERT_GB (150 GB) since " \
        "19 Oct 03:33 UTC" in rec["msg"], rec["msg"]
    assert "past RELAY_DAY_ALERT_GB (100 GB) since 19 Oct 01:33 UTC" in rec["msg"], "since it was first past"
    # a new month: nothing past, cleared
    with cloud.store.connect() as c:
        c.execute("DELETE FROM relay_usage")
    clock[0] += relays.USAGE_EVERY
    assert watch.bytes_once(conn) == ["their bytes are back under the alerts"] and records() == []
    clock[0] += relays.USAGE_EVERY
    assert watch.bytes_once(conn) == []
    # a record left from before a restart goes at a new watch's first read
    monkeypatch.setenv("MB_RELAY_MONTH_ALERT_GB", "0.000001")
    report(cloud, sin, 121 * relays.GB)
    clock[0] += relays.USAGE_EVERY
    assert watch.bytes_once(conn) == ["Our relays sent 1.0 GB this month"] and len(records()) == 1
    monkeypatch.delenv("MB_RELAY_MONTH_ALERT_GB")
    assert relays.Watch().bytes_once(conn) == ["their bytes are back under the alerts"] and records() == []


def test_the_bytes_watch_waits_out_a_cloud_that_doesn_t_answer_and_a_bad_alert_is_said(core, monkeypatch):
    conn = core["conn"]

    def down(req, timeout):
        raise urllib.error.URLError("timed out")
    monkeypatch.setattr(relays.urllib.request, "urlopen", down)
    watch = relays.Watch()
    assert watch.bytes_once(conn) == [] and watch.read_at is None, "asked again at the next pass"
    for name, bad in (("MB_RELAY_MONTH_ALERT_GB", "lots"), ("MB_RELAY_DAY_ALERT_GB", "0")):
        monkeypatch.setenv(name, bad)
        with pytest.raises(settings.SettingError, match=name):
            watch.bytes_once(conn)
        monkeypatch.delenv(name)


def test_the_cloud_s_bytes_are_read_as_core_takes_them(monkeypatch):
    monkeypatch.setenv("MB_CLOUD_TOKEN", "james.x")
    answer = {"day": "2026-10-20", "relays": [
        {"relay": "sin1", "today": {"sent": 5, "recv": 1}, "month": {"sent": 9, "recv": 2}, "since": "2026-10-01"},
        {"relay": "bad", "today": {"sent": "x", "recv": 1}, "month": {"sent": 9, "recv": 2}},
        {"relay": "half", "today": {"sent": 1, "recv": 1}}, "nope"]}
    monkeypatch.setattr(relays.urllib.request, "urlopen", lambda req, timeout: Answer(json.dumps(answer).encode()))
    assert relays.usage() == [{"relay": "sin1", "since": "2026-10-01", "today": {"sent": 5, "recv": 1},
                               "month": {"sent": 9, "recv": 2}}]
