"""GetToday answers the same on both cores (MB-1048): with MB_TEST_CORE=rust, each Today here is the Rust core's and
is checked against Python's for the same request on the same database: every section, around each zone's midnight
(far east and far west of UTC), the person's order and the sections asked for, an extension's section from its node,
and the time zones and requests the Rust core hands back or refuses."""

import time
from datetime import datetime, timedelta
from zoneinfo import ZoneInfo

import pytest

from messageboard.server import post_pins
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_panes import NODE, core, stream  # noqa: F401  (core is a fixture)
from tests.test_rust_work_reads import same
from tests.test_today import add, heartbeat, new_task, say, seeded

pytestmark = pytest.mark.both_cores
ZONES = ("Europe/London", "Pacific/Kiritimati", "Pacific/Pago_Pago")


def midnight(zone: str) -> float:
    """When today started in the zone."""
    z = ZoneInfo(zone)
    return datetime.combine(datetime.now(z).date(), datetime.min.time(), tzinfo=z).timestamp()


def at(conn, table: str, row: int, column: str, when: float):
    conn.execute(f"UPDATE {table} SET {column} = ? WHERE id = ?", (when, row))


def n(ref: str) -> int:
    return int(ref.rsplit("_", 1)[1])


def board(env) -> dict:  # noqa: F811
    """Seeded's decision, run, closed task and ✅ result, and more of each kind: a question asked of james, an agent's
    finished run, todos open and done, results and closed tasks on each side of a midnight, james's pins (a post, a
    post with its thread, a reply, a DM's, a deleted one, one with no text, a long one), all set by `around`."""
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    s = seeded(env)
    ch = s["channel"]
    question = say(c, scene, ch, "@james could you check the lights?")
    early = say(c, scene, ch, "**✅ Shipped the build**")
    plain = say(c, scene, ch, "@james no tick here")
    early_task = new_task(c, james, "Earlier")
    dm = c.post("/api/dms", json={"handle": "scene"}, headers=james).json()["id"]
    in_dm = say(c, scene, dm, "a word in the DM")
    reply = c.post(f"/api/channels/{ch}/messages", json={"body": "a reply", "in_thread": n(question["id"])},
                   headers=editor).json()["id"]
    gone = say(c, editor, ch, "soon gone")
    long = say(c, editor, ch, "word " * 60 + "\n\n  spaced\tout")
    todos = [add(c, james, t)["id"] for t in ("Open", "Done today", "Done yesterday", "Made tomorrow")]
    conn = s["conn"]
    conn.execute("UPDATE items SET category = 'done', closed_at = ? WHERE id = ?", (time.time(), n(early_task["id"])))
    conn.execute("UPDATE messages SET deleted = 1 WHERE id = ?", (n(gone["id"]),))
    empty = conn.execute("INSERT INTO messages (channel_id, author_id, body, created_at) VALUES (?, "
                         "(SELECT id FROM members WHERE handle = 'editor'), '', ?) RETURNING id",
                         (ch, time.time())).fetchone()[0]
    me = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    for post, thread in ((n(question["id"]), True), (n(in_dm["id"]), False), (reply, False), (n(gone["id"]), False),
                         (empty, False), (n(long["id"]), False), (n(plain["id"]), False)):
        post_pins.pin(conn, me, post, 1, thread)
    conn.execute("""INSERT INTO agent_runs (member_id, channel_id, status, started_at, finished_at)
                    VALUES ((SELECT id FROM members WHERE handle = 'editor'), ?, 'done', ?, ?)""",
                 (ch, time.time() - 60, time.time() - 30))
    finished = conn.execute("SELECT MAX(id) FROM agent_runs").fetchone()[0]
    return {**s, "early": n(early["id"]), "late": n(s["result"]["id"]), "early_task": n(early_task["id"]),
            "late_task": n(s["task"]["id"]), "todos": [n(t) for t in todos], "finished": finished}


def around(b: dict, zone: str):
    """Each timed thing a minute either side of the zone's midnight: one of each pair today there, one the day before
    (and a todo made tomorrow)."""
    conn, start = b["conn"], midnight(zone)
    before, after = start - 60, start + 60
    at(conn, "messages", b["early"], "created_at", before)
    at(conn, "messages", b["late"], "created_at", after)
    at(conn, "items", b["early_task"], "closed_at", before)
    at(conn, "items", b["late_task"], "closed_at", after)
    at(conn, "agent_runs", b["finished"], "started_at", before)
    opened, today_, yesterday, tomorrow = b["todos"]
    at(conn, "todos", today_, "done_at", after)
    at(conn, "todos", yesterday, "done_at", before)
    at(conn, "todos", tomorrow, "created_at", start + 86400 + 60)
    at(conn, "todos", opened, "created_at", before - 86400)


def test_every_section_around_each_zones_midnight(env):  # noqa: F811
    """Kiritimati is 14 hours ahead of UTC and Pago Pago 11 behind: each one's midnight falls on another UTC day, and
    what's either side of it lands on the same side on both cores, in every zone."""
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    b = board(env)
    c.patch("/v1/me/config", headers=james, json={"version": 0, "values": {
        "app.today.sections": ["pinned", "rings", "needs_you", "todos", "done"]}})
    for zone in ZONES:
        around(b, zone)
        for other in ZONES:
            for who in (scene, editor):
                same(c, who, "today", tz=other, available="true")
        got = same(c, james, "today", tz=zone)
        assert [s["id"] for s in got["today"]["sections"]] == ["pinned", "rings", "needs_you", "todos", "done"]
        sections = {s["id"]: s["blocks"] for s in got["today"]["sections"]}
        done = [i["id"] for i in sections["done"][0]["list"]["items"]]
        assert f"post_{b['late']}" in done and f"post_{b['early']}" not in done, zone
        assert f"item_{b['late_task']}" in done and f"item_{b['early_task']}" not in done, zone
        todos = [(i["text"], i.get("done", False)) for i in sections["todos"][0]["input"]["checklist"]["items"]]
        assert todos == [("Open", False), ("Done today", True)], zone
        assert len(sections["pinned"][0]["list"]["items"]) == 7 and sections["pinned"][1]["name"] == "pinned.all"


def test_the_sections_asked_for_and_each_order(env):  # noqa: F811
    c, james = env["client"], env["james"]
    seeded(env)
    for sections in ([], ["todos", "done", "todos", "ext:nobody/nothing", "weather", 3], "not a list"):
        c.patch("/v1/me/config", headers=james, json={
            "version": c.get("/v1/me/config", headers=james).json()["config"].get("version", 0),
            "values": {"app.today.sections": sections}})
        same(c, james, "today", tz="Europe/London")
        same(c, james, "today", tz="Europe/London", sections=["done", "rings"])
        same(c, james, "today", tz="Europe/London", sections=["pinned"])
    same(c, james, "today", tz="Asia/Kolkata", available="true")


@pytest.mark.parametrize("tz", ["Mars/Olympus", "europe/london", "../etc/passwd", "UTC", "Etc/GMT+12"])
def test_a_zone_not_in_rusts_database_is_pythons_to_decide(env, tz):  # noqa: F811
    """jiff's copy of the tz database answers the zones it has under their own names; any other is handed to Python's
    core, whose zones decide it: a 422 for one that isn't a zone."""
    c, james = env["client"], env["james"]
    seeded(env)
    known = tz in ("UTC", "Etc/GMT+12")
    got = same(c, james, "today", "rust" if known else "python", tz=tz)
    if tz == "Mars/Olympus":
        assert got["error"]["message"] == "tz: 'Mars/Olympus' isn't a time zone; an IANA one, like Europe/London"


@pytest.mark.parametrize("params", [{"tz": ""}, {"tz": "x" * 65}, {"tz": "UTC", "sections": ["rings", "Bad"]},
                                    {"tz": "UTC", "sections": ["Bad", "done", "ext:Nope"]},
                                    {}])
def test_what_it_refuses_it_refuses_alike(env, params):  # noqa: F811
    c, james = env["client"], env["james"]
    same(c, james, "today", **params)


def test_an_extensions_section_from_its_nodes_report(core):  # noqa: F811
    c, james = core["c"], core["james"]
    reviews = {"id": "reviews", "title": "Reviews", "pane": "view", "target": {"url": "https://example.com/x"}}
    report = {"id": "notes", "version": "0.1.0", "state": "running", "today": [reviews]}
    idle = {"id": "idle", "version": "0.1.0", "state": "stopped", "today": [{**reviews, "title": "Idle"}]}
    c.patch("/v1/me/config", headers=james, json={"version": 0, "values": {
        "app.today.sections": ["ext:notes/reviews", "todos", "ext:idle/reviews"]}})
    without = {**NODE, "extensions": [report, idle]}
    with stream(c, core["mac"], {**without, "kinds": [*NODE["kinds"], "pane.open"]}):
        heartbeat(c, core["mac"])
        got = same(c, james, "today", tz="Europe/London", available="true")
        assert [s["id"] for s in got["today"]["sections"]] == ["ext:notes/reviews", "todos"]
    with stream(c, core["mac"], {**without, "kinds": [k for k in NODE["kinds"] if k != "pane.open"]}):
        heartbeat(c, core["mac"])
        got = same(c, james, "today", tz="Europe/London", available="true")
        assert [s["id"] for s in got["today"]["sections"]] == ["todos"], "no pane.open: no section"


def test_the_day_is_the_zones_day(env):  # noqa: F811
    c, james = env["client"], env["james"]
    for zone in ZONES:
        day = same(c, james, "today", tz=zone)["today"]["day"]
        now = datetime.now(ZoneInfo(zone)).date()
        assert (day["year"], day["month"], day["day"]) in {(d.year, d.month, d.day) for d in
                                                           (now, now - timedelta(days=1))}
