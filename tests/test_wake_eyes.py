"""👀 only when the agent has really been woken and will answer (James, thread 649 [14207]): core put it on the post
that woke an agent as it *queued* the run, so runs that failed, hit a usage limit or ended without a word left it
behind. It goes on once the node says the session has the post (the wake or prompt reported done), and comes off
when the run ends without answering it, with @board saying why in the channel when the run failed, was stopped or
hit a limit."""

import time

from messageboard.server import db
from tests.test_core_wakes import LIMIT, UNTIL, core, general, node, thread  # noqa: F401  (core is a fixture)
from tests.test_wake_events import call, done, posts, wakes, warm, woken


def reacted(core, post: int, emoji: str) -> list[str]:
    """Who has reacted `emoji` on a post."""
    conn = db.connect(core["data"] / "board.db")
    try:
        return [r[0] for r in conn.execute("""SELECT m.handle FROM reactions x JOIN members m ON m.id = x.member_id
                                              WHERE x.message_id = ? AND x.emoji = ?""", (post, emoji))]
    finally:
        conn.close()


def eyes(core, post: int) -> list[str]:
    return reacted(core, post, "👀")


def thumbs(core, post: int) -> list[str]:
    return reacted(core, post, "👍")


def notes(core, root: int) -> list[str]:
    """What @board said in the channel of post `root`, after it."""
    return [b for a, b in posts(core, root) if a == "board"]


def took(c, mac, cmd):
    """The node's word that it did it: the run started, or the prompt went into the session."""
    assert c.patch(f"/api/requests/{cmd['id']}", headers=mac,
                   json={"status": "done", "message": "started"}).status_code == 200


def test_eyes_come_once_the_session_has_the_post_and_stay_on_what_it_answered(core):
    c, mac, james, scene = core["c"], core["mac"], core["james"], core["scene"]
    ch = general(c, james)
    with node(c, mac) as ws:
        warm(c, james, ch)
        loft = thread(c, james, "Loft", "@scene relight the loft")["id"]
        wake = woken(core, ws)
        assert wake["kind"] == "agent.wake" and eyes(core, loft) == []        # queued: not yet
        took(c, mac, wake)
        assert eyes(core, loft) == ["scene"]
        # a post for it while its run goes: into that run, its 👀 once the node typed it in
        barn = thread(c, james, "Barn", "@scene and the barn")["id"]
        prompt = woken(core, ws)
        assert prompt["kind"] == "agent.prompt" and eyes(core, barn) == []
        took(c, mac, prompt)
        assert eyes(core, barn) == ["scene"]
        # it answers the loft (in its post's thread) and ✅s a third, and says nothing on the barn
        hay = thread(c, james, "Hay", "@scene and the hay")["id"]
        third = woken(core, ws)
        took(c, mac, third)
        text, err = call(c, scene, "create_post", in_thread=f"post_{loft}", blocks=["Relit: a warmer key from the left."])
        assert not err, text
        text, err = call(c, scene, "create_reaction", post=hay, emoji="✅")
        assert not err, text
        done(c, mac, wake)
        # what it answered keeps its 👀; the barn's becomes a 👍, "seen, nothing to say", and no note: a run that ends
        # done without a word on a post chose not to answer (a thanks, an FYI: James, 649 [14448])
        assert eyes(core, loft) == ["scene"] and eyes(core, hay) == ["scene"] and eyes(core, barn) == []
        assert thumbs(core, barn) == ["scene"] and thumbs(core, loft) == [] and thumbs(core, hay) == []
        assert notes(core, loft) == [] and notes(core, hay) == [] and notes(core, barn) == []


def test_a_refused_wake_has_none_a_failed_run_says_why_and_a_limit_says_so(core):
    c, mac, james = core["c"], core["mac"], core["james"]
    ch = general(c, james)
    with node(c, mac) as ws:
        warm(c, james, ch)
        # refused by its node: never had one, and nothing's said of it
        loft = thread(c, james, "Loft", "@scene relight the loft")["id"]
        wake = woken(core, ws)
        why = "@scene has run 9 going: posts go into it with agent.prompt"
        c.patch(f"/api/requests/{wake['id']}", headers=mac, json={"status": "failed", "message": why})
        c.patch(f"/api/runs/{wake['params']['run_id']}", headers=mac, json={"status": "failed", "error": why})
        assert eyes(core, loft) == [] and notes(core, loft) == []
        # started, then failed without a word: off, and why (its words in code, so they @mention nobody)
        barn = thread(c, james, "Barn", "@scene and the barn")["id"]
        wake = woken(core, ws)
        took(c, mac, wake)
        assert eyes(core, barn) == ["scene"]
        c.patch(f"/api/runs/{wake['params']['run_id']}", headers=mac,
                json={"status": "failed", "error": "claude exited with 1: @editor's `model` is unknown"})
        assert eyes(core, barn) == [] and thumbs(core, barn) == []
        assert notes(core, barn) == ["🔇 `@scene`'s run failed: `claude exited with 1: @editor's 'model' is "
                                     "unknown`, so nothing answered this. Mention it again to try once more."]
        time.sleep(0.5)
        # at its account's limit: off, and the limit's own note says so (not a second one)
        hay = thread(c, james, "Hay", "@scene and the hay")["id"]
        wake = woken(core, ws)
        took(c, mac, wake)
        c.patch(f"/api/runs/{wake['params']['run_id']}", headers=mac,
                json={"status": "failed", "error": LIMIT["message"], "limit": LIMIT})
        assert eyes(core, hay) == []
        [note] = notes(core, hay)
        assert note.startswith("🔇 `@scene` can't answer: its Claude account on studio is out of usage")
        assert UNTIL in note


def test_a_hung_run_gives_back_what_it_didnt_answer_once(core):
    """MB-941: a run its node ended as hung (`give_back`: its session went quiet mid-turn, so never read what it was
    given, and its node put it away). What it didn't answer loses its 👀, its thread is told it wakes the agent again,
    and it does, at once, in a new run that starts its session again: core doesn't still take the session as open and
    prompt it. What it answered stays its own. A run that hangs on the same post again doesn't give it back twice: its
    thread is asked to mention it, as for any failed run, and nothing wakes it a third time."""
    c, mac, james, scene = core["c"], core["mac"], core["james"], core["scene"]
    ch = general(c, james)
    with node(c, mac) as ws:
        warm(c, james, ch)
        loft = thread(c, james, ch, "Loft", "@scene relight the loft")["id"]
        wake = woken(core, ws)
        took(c, mac, wake)
        report = {"machine": "studio", "sessions": [{"handle": "scene", "state": "working",
                                                     "session_id": wake["params"]["session"]["id"]}]}
        assert c.post("/api/agent/resident", headers=mac, json=report).status_code == 200
        barn = thread(c, james, ch, "Barn", "@scene and the barn")["id"]
        prompt = woken(core, ws)
        assert prompt["kind"] == "agent.prompt"
        took(c, mac, prompt)
        text, err = call(c, scene, "create_post", in_thread=f"post_{loft}", blocks=["Relit: a warmer key from the left."])
        assert not err, text
        run = wake["params"]["run_id"]
        why = "@scene's session said nothing for 30 min mid-turn, with no tool going"
        c.patch(f"/api/runs/{run}", headers=mac, json={"status": "failed", "error": why, "give_back": True})
        assert eyes(core, loft) == ["scene"] and eyes(core, barn) == []
        hung = f"🔇 `@scene`'s run failed: `{why}`, so nothing answered this yet. It's woken again for it."
        assert notes(core, barn) == [hung]
        again = woken(core, ws)
        assert again["kind"] == "agent.wake" and again["params"]["run_id"] != run, "its session's gone: started again"
        assert "and the barn" in again["params"]["prompt"] and "relight the loft" not in again["params"]["prompt"]
        # it hangs on the barn again: given back once only
        took(c, mac, again)
        c.patch(f"/api/runs/{again['params']['run_id']}", headers=mac,
                json={"status": "failed", "error": why, "give_back": True})
        assert eyes(core, barn) == []
        assert notes(core, barn) == [hung, f"🔇 `@scene`'s run failed: `{why}`, so nothing answered this. Mention it "
                                           "again to try once more."]
        time.sleep(1.0)
        assert len(wakes(core)) == core["taken"], "nothing woke it a third time"


def test_a_run_whose_end_came_first_gets_none(core):
    """The node's report that it started can come after the run's end (a run that failed at once): no 👀 then."""
    c, mac, james = core["c"], core["mac"], core["james"]
    ch = general(c, james)
    with node(c, mac) as ws:
        warm(c, james, ch)
        loft = thread(c, james, "Loft", "@scene relight the loft")["id"]
        wake = woken(core, ws)
        c.patch(f"/api/runs/{wake['params']['run_id']}", headers=mac, json={"status": "done"})
        took(c, mac, wake)
        assert eyes(core, loft) == []
