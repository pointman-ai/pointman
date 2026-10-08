"""Each run says which project item it's working on (MB-212), for the page of everyone at work: the
item whose own thread it's in, else the item it last changed, else the item the post that woke it
names. A run changing an item is a run.updated event, so the page stays live."""

import time

from messageboard.server import db
from tests.test_board import channel_id, env  # noqa: F401  (env is a fixture)


def test_a_run_says_which_item_it_works_on(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    base = "/v1/workspaces/ws_1"
    c.post(f"{base}/items", json={"level": "project", "title": "Message Board", "key": "MB"}, headers=james)
    c.post(f"{base}/items", json={"level": "epic", "title": "Presence", "parent": "MB"}, headers=james)         # MB-1
    for title in ("Activity", "Kanban"):                                                                        # MB-2, MB-3
        c.post(f"{base}/items", json={"level": "task", "title": title, "parent": "MB-1"}, headers=james)
    general = channel_id(c, james, "general")
    root = c.post(f"{base}/channels/ch_{general}/threads", json={"title": "Work", "text": "@scene please do MB-3"},
                  headers=james).json()
    thread = int(root["id"][4:])

    def run_in(channel: int, thread_id: int, trigger: int | None) -> int:
        conn = db.connect(env["data"] / "board.db")
        try:
            sid = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()["id"]
            return conn.execute("""INSERT INTO agent_runs (member_id, channel_id, thread_id, trigger_message_id, status,
                                   started_at) VALUES (?, ?, ?, ?, 'running', ?) RETURNING id""",
                                (sid, channel, thread_id, trigger, time.time())).fetchone()[0]
        finally:
            conn.close()

    def item(run: int) -> dict | None:
        runs = {r["id"]: r for r in c.get(f"{base}/runs?active=true", headers=james).json()["items"]}
        assert c.get(f"{base}/runs/run_{run}", headers=james).json()["item"] == runs[f"run_{run}"]["item"]
        return runs[f"run_{run}"]["item"]

    run = run_in(general, thread, thread)
    got = item(run)                                           # the post that woke it names MB-3
    assert (got["ref"], got["title"], got["how"], got["state"]) == ("MB-3", "Kanban", "mentioned", "Backlog")
    assert got["epic"]["ref"] == "MB-1" and got["epic"]["title"] == "Presence"
    cursor = c.get(f"{base}/events", headers=james).json()["next"]
    c.post(f"{base}/items/MB-2/moves", json={"to": "active"}, headers=scene)    # it changes MB-2: that's its work now
    assert (item(run)["ref"], item(run)["how"]) == ("MB-2", "changed")
    said = c.get(f"{base}/events?after={cursor}", headers=james).json()["items"]
    assert any(e["type"] == "run.updated" and (e.get("run") or {}).get("item", {}).get("ref") == "MB-2" for e in said)
    # in an item's own thread: that item, whatever it changes
    own = c.post(f"{base}/items/MB-3/thread", headers=james).json()["thread"]
    projects = int(c.get(f"{base}/threads/{own}", headers=james).json()["channel"][3:])
    there = run_in(projects, int(own[4:]), None)
    assert (item(there)["ref"], item(there)["how"]) == ("MB-3", "thread")
    # a run with no item in sight has none
    plain = run_in(general, int(c.post(f"{base}/channels/ch_{general}/threads", json={"title": "Chat", "text": "hi"},
                                       headers=james).json()["id"][4:]), None)
    assert item(plain) is None
    # the first ref a post names that is an item, however many it names: looked up together, so the list
    # costs the same for a post naming twenty as for one naming one (loupe, thread 2800 [5063]: 74 lookups)
    import re

    def statements() -> int:
        r = c.get(f"{base}/runs", headers=james)
        return int(re.search(r'desc="(\d+) statements"', r.headers["server-timing"])[1])

    one = c.post(f"{base}/channels/ch_{general}/threads", json={"title": "One", "text": "MB-3 please"}, headers=james)
    run_in(general, int(one.json()["id"][4:]), int(one.json()["id"][4:]))
    statements()                                              # the token's first call notes it was seen
    before = statements()
    many = c.post(f"{base}/channels/ch_{general}/threads", headers=james, json={
        "title": "Refs", "text": "UTF-8, ISO-8601, MB-99, " + ", ".join(f"XY-{i}" for i in range(20)) + ", MB-2, MB-3"})
    lots = run_in(general, int(many.json()["id"][4:]), int(many.json()["id"][4:]))
    assert (item(lots)["ref"], item(lots)["how"]) == ("MB-2", "mentioned")
    assert statements() == before
