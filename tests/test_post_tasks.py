"""A post given a task after it's written, or one taken off it, and the tasks it's likeliest about (MB-535; James,
thread 2141 [15655]): LinkPost, UnlinkPost and SuggestTasks through their routes, MCP tools and slash commands, as
post_tasks.py says them."""

import httpx
import pytest

from messageboard.server import db, post_tasks
from tests.test_board import call, env  # noqa: F401  (env is a fixture)
from tests.test_typed_events import cursor, of, since
from tests.test_typed_projects import NEXT, ok, project


def task(c, who, title, key="PFE", state=None, body=None) -> dict:
    work = {"title": title, **({"body": body} if body else {})}
    made = ok(c.post(f"{NEXT}/tasks", headers=who, json={"project": {"name": key}, "task": {"work": work}}),
              201)["task"]
    if state:
        ok(c.post(f"{NEXT}/tasks/{made['ref']}:transition", headers=who, json={"to": state}))
    return made


def new_channel(c, who, name, *words) -> str:
    """A new channel, with a first post of `words` if given: its id (ch_N)."""
    return ok(c.post(f"{NEXT}/channels", headers=who, json={
        "name": name, "blocks": [{"text": {"markdown": w}} for w in words]}), 201)["channel"]["id"]


def new_post(c, who, channel, *words, **more) -> dict:
    """A post in a channel (ch_N)."""
    return ok(c.post(f"{NEXT}/posts", headers=who, json={
        "channel": {"id": channel}, "blocks": [{"text": {"markdown": w}} for w in words], **more}), 201)["post"]


def link(c, who, post, ref, **more):
    return c.post(f"{NEXT}/posts/{post}:link", headers=who, json={"task": {"name": ref}, **more})


def unlink(c, who, post, ref):
    return c.post(f"{NEXT}/posts/{post}:unlink", headers=who, json={"task": {"name": ref}})


def tasks_of(post: dict) -> tuple[str | None, list[str]]:
    """A post's own task's ref, and every task it's about (its own first)."""
    return post.get("item", {}).get("task", {}).get("name"), [t["name"] for t in post.get("tasks", [])]


def suggested(c, who, post, **more) -> list[dict]:
    """SuggestTasks' answer, each with its task's ref and category from Linked."""
    body = ok(c.post(f"{NEXT}/tasks:suggest", headers=who, json={"post": {"id": post}, **more}))
    summary = {t["id"]: t for t in body.get("linked", {}).get("tasks", [])}
    return [{**s, "ref": summary[s["task"]["id"]]["ref"], "category": summary[s["task"]["id"]]["state"]["category"]}
            for s in body.get("suggestions", [])]


def board_db(env):  # noqa: F811
    return db.connect(env["data"] / "board.db")


@pytest.mark.both_cores
def test_a_post_is_given_tasks_and_has_them_taken_off(env):  # noqa: F811
    """Anyone who sees a post links it, by ref or id: its own task when it has none, else one of its others, or its own
    with `own` (the one it had stays among them). Each change is a post.edited with no "edited" mark; a task it has
    already changes nothing. Unlinked, its own or another, it's off."""
    c, james, scene = env["client"], env["james"], env["scene"]
    project(c, james, key="PFE")
    a, b, d = (task(c, james, t) for t in ("Relay cost guards", "Inline video", "Spawn cards"))
    notes = new_channel(c, james, "Notes", "egress is high on the Singapore relay")
    post = new_post(c, james, notes, "and the cap?")["id"]
    start = cursor(c, james)

    r = ok(link(c, scene, post, a["ref"]))
    assert tasks_of(r["post"]) == (a["ref"], [a["ref"]]) and "editedAt" not in r["post"]
    assert a["ref"] in {t["ref"] for t in r["linked"]["tasks"]}
    edited = of(since(c, james, start), "postEdited")
    assert [e["postEdited"]["post"]["id"] for e in edited] == [post]
    assert tasks_of(edited[0]["postEdited"]["post"])[0] == a["ref"] and "editedAt" not in edited[0]["postEdited"]["post"]

    # the same again: nothing changes, nothing is sent
    mark = cursor(c, james)
    assert tasks_of(ok(link(c, james, post, a["ref"]))["post"])[0] == a["ref"]
    assert of(since(c, james, mark), "postEdited") == []

    # another, by id: one of its others; then its own with `own`, the one it had kept
    r = ok(c.post(f"{NEXT}/posts/{post}:link", headers=james, json={"task": {"id": b["id"]}}))
    assert tasks_of(r["post"]) == (a["ref"], [a["ref"], b["ref"]])
    r = ok(link(c, james, post, d["ref"], own=True))
    assert tasks_of(r["post"]) == (d["ref"], [d["ref"], b["ref"], a["ref"]])
    r = ok(link(c, james, post, b["ref"], own=True))      # one of its others becomes its own
    assert tasks_of(r["post"]) == (b["ref"], [b["ref"], a["ref"], d["ref"]])

    # taken off: its own, then another; again changes nothing
    r = ok(unlink(c, scene, post, b["ref"]))
    assert tasks_of(r["post"]) == (None, [a["ref"], d["ref"]]) and "editedAt" not in r["post"]
    r = ok(unlink(c, scene, post, a["ref"]))
    assert tasks_of(r["post"]) == (None, [d["ref"]])
    mark = cursor(c, james)
    assert tasks_of(ok(unlink(c, scene, post, a["ref"]))["post"]) == (None, [d["ref"]])
    assert of(since(c, james, mark), "postEdited") == []
    assert ok(c.get(f"{NEXT}/posts", headers=james, params={"task": d["ref"]}))["posts"][0]["id"] == post
    conn = board_db(env)
    try:
        assert conn.execute("SELECT edited_at FROM messages WHERE id = ?", (int(post[5:]),)).fetchone()[0] is None
        assert [(r["action"], db.loads(r["detail"], {})) for r in conn.execute(
            "SELECT action, detail FROM audit WHERE action LIKE 'post.%link' ORDER BY id")] == [
            ("post.link", {"task": f"item_{a['id'][5:]}", "own": True}),
            ("post.link", {"task": f"item_{b['id'][5:]}", "own": False}),
            ("post.link", {"task": f"item_{d['id'][5:]}", "own": True}),
            ("post.link", {"task": f"item_{b['id'][5:]}", "own": True}),
            ("post.unlink", {"task": f"item_{b['id'][5:]}"}),
            ("post.unlink", {"task": f"item_{a['id'][5:]}"})]
    finally:
        conn.close()


@pytest.mark.both_cores
def test_what_linking_refuses(env):  # noqa: F811
    """A task its words name can't come off (409: edit the post); @board's alert posts can't change (409); an
    archived channel's posts can't either; an unknown ref, another workspace's task and a post you can't see are 404s;
    a moved task's old ref still finds it."""
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    project(c, james, key="PFE")
    project(c, james, key="GTM")
    a = task(c, james, "Relay cost guards")
    notes = new_channel(c, james, "Notes", "Root")
    named = new_post(c, james, notes, f"this is {a['ref']} again")
    assert tasks_of(named) == (None, [a["ref"]])
    r = unlink(c, scene, named["id"], a["ref"])
    assert r.status_code == 409 and f"its words name {a['ref']}: edit the post to drop it" in r.text, r.text
    assert ok(link(c, scene, named["id"], a["ref"]))["post"].get("item") is None    # it has it: nothing changes

    alert = new_post(c, james, notes, "PFE-1 is ready")["id"]
    conn = board_db(env)
    try:
        conn.execute("UPDATE messages SET meta = ? WHERE id = ?", (db.dumps({"ready": {"for": [1]}}), int(alert[5:])))
        conn.execute("INSERT INTO workspaces (id, slug, name, created_at) VALUES (2, 'bravo', 'Bravo', 0)")
        conn.execute("""INSERT INTO items (workspace_id, level, kind, ref, title, state, category, rank, created_at,
                                           updated_at) VALUES (2, 'task', 'task', 'ZZ-1', 'Theirs', 'Todo', 'todo', 'a',
                                           0, 0)""")
        theirs = conn.execute("SELECT id FROM items WHERE ref = 'ZZ-1'").fetchone()[0]
    finally:
        conn.close()
    for r in (link(c, james, alert, a["ref"]), unlink(c, james, alert, a["ref"])):
        assert r.status_code == 409 and "@board's alert" in r.text, r.text

    plain = new_post(c, james, notes, "nothing named")["id"]
    for bad in ("PFE-999", "ZZ-1"):
        r = link(c, james, plain, bad)
        assert r.status_code == 404 and f"no task {bad}" in r.text, r.text
    r = c.post(f"{NEXT}/posts/{plain}:link", headers=james, json={"task": {"id": f"task_{theirs}"}})
    assert r.status_code == 404, r.text
    assert c.post(f"{NEXT}/posts/post_999999:link", headers=james, json={"task": {"name": a["ref"]}}).status_code == 404

    # a moved task's old ref (MB-625) finds it, and the post answers with its new one
    moved = ok(c.post(f"{NEXT}/tasks/{a['ref']}:move", headers=james, json={"to": {"name": "GTM"}}))["task"]
    assert tasks_of(ok(link(c, james, plain, a["ref"]))["post"]) == (moved["ref"], [moved["ref"]])

    # a DM you're not in: 404 on all three, before the task is even looked at
    dm = ok(c.post(f"{NEXT}/dms:open", headers=james, json={"members": [{"name": "editor"}]}))
    hidden = new_post(c, james, dm["channel"]["id"], "between us")["id"]
    for r in (link(c, scene, hidden, moved["ref"]), unlink(c, scene, hidden, moved["ref"]),
              c.post(f"{NEXT}/tasks:suggest", headers=scene, json={"post": {"id": hidden}})):
        assert r.status_code == 404 and r.json()["error"]["code"] == "not_found", r.text
    assert tasks_of(ok(link(c, editor, hidden, moved["ref"]))["post"])[0] == moved["ref"]

    # an archived channel's posts don't change
    ok(c.post(f"{NEXT}/channels/{notes}:archive", headers=james, json={}))
    r = link(c, james, plain, "GTM-1", own=True)
    assert r.status_code == 409, r.text


@pytest.mark.both_cores
def test_unlinked_stays_unlinked_in_its_tasks_own_channel(env):  # noqa: F811
    """A post in a task's own channel is about it as it's written; taken off, it stays off (the channel's task is only
    a new post's), and the next post there is about it as before."""
    c, james = env["client"], env["james"]
    project(c, james, key="PFE")
    a = task(c, james, "Relay cost guards")
    own = ok(c.post(f"{NEXT}/tasks/{a['ref']}:discuss", headers=james, json={}))["task"]["work"]["channel"]["id"]
    first = new_post(c, james, own, "egress numbers attached")
    assert tasks_of(first)[0] == a["ref"]
    assert tasks_of(ok(unlink(c, james, first["id"], a["ref"]))["post"]) == (None, [])
    assert tasks_of(ok(c.get(f"{NEXT}/posts/{first['id']}", headers=james))["post"]) == (None, [])
    assert tasks_of(new_post(c, james, own, "and the cap"))[0] == a["ref"]


def seeded(c, james, scene) -> dict:
    """A project and a channel about several of its tasks in different ways."""
    project(c, james, key="PFE")
    refs = {
        "relay": task(c, james, "Relay cost guards", body="Cap egress on the Singapore relay before it bills"),
        "video": task(c, james, "Inline video in posts"),
        "registry": task(c, james, "Relay registry", state="Done"),
        "grade": task(c, james, "Grade the intro", state="In progress"),
        "spawn": task(c, james, "Spawn cards in threads"),
        "panels": task(c, james, "Projects as panels"),
        "old": task(c, james, "Old panels layout", state="Done"),
    }
    own = ok(c.post(f"{NEXT}/tasks/{refs['panels']['ref']}:discuss", headers=james, json={}))["task"]["work"]["channel"]["id"]
    new_post(c, james, own, "first pass at the layout")                               # its channel's task
    new_post(c, scene, own, "the card work is next", task={"name": refs["spawn"]["ref"]})
    new_post(c, scene, own, "cards render now", task={"name": refs["spawn"]["ref"]})
    new_post(c, james, own, f"the colours wait on {refs['grade']['ref']}")
    target = new_post(c, james, own, "the singapore relay egress is too high, can we cap it?")
    return {**{k: v["ref"] for k, v in refs.items()}, "ids": {k: v["id"] for k, v in refs.items()}, "channel": own,
            "target": target["id"]}


def test_suggestions_rank_what_the_channel_and_the_words_say(env):  # noqa: F811
    """On a seeded channel: the channel's own task first, then the post's own words above what only the channel says
    (tasks posts there have, refs it names, its words); a closed task on a weak match isn't suggested; the tasks the
    post has aren't either; each says why."""
    c, james, scene = env["client"], env["james"], env["scene"]
    s = seeded(c, james, scene)
    ok(unlink(c, james, s["target"], s["panels"]))      # (its channel's)
    got = suggested(c, james, s["target"])
    why = {g["ref"]: g["why"] for g in got}
    order = [g["ref"] for g in got]
    assert order[:2] == [s["panels"], s["relay"]], got
    assert (why[s["panels"]], why[s["relay"]], why[s["spawn"]], why[s["grade"]]) == (
        "this channel's task", "matches 'singapore'", "linked 2× in this channel", "named in this channel")
    assert s["registry"] not in why and s["old"] not in why      # closed, on a weak match
    assert got[0]["task"] == {"id": s["ids"]["panels"], "name": s["panels"]}
    assert all(0 < g["score"] <= 1 for g in got) and [g["score"] for g in got] == sorted(
        (g["score"] for g in got), reverse=True)
    assert suggested(c, james, s["target"], limit=2) == got[:2]
    assert c.post(f"{NEXT}/tasks:suggest", headers=james, json={"post": {"id": s["target"]}, "limit": 0}
                  ).status_code == 422

    # linked, its task isn't suggested to it; nor is one its words name
    ok(link(c, james, s["target"], s["relay"]))
    assert s["relay"] not in [g["ref"] for g in suggested(c, james, s["target"])]
    named = new_post(c, james, s["channel"], f"{s['video']} first, then the relay")["id"]
    assert s["video"] not in [g["ref"] for g in suggested(c, james, named)]


def test_open_tasks_first_and_closed_ones_only_on_a_strong_match(env):  # noqa: F811
    """A closed task named in the channel is suggested, after the open ones, and so is one whose title the post has;
    one that only shares a word isn't."""
    c, james, scene = env["client"], env["james"], env["scene"]
    s = seeded(c, james, scene)
    new_post(c, james, s["channel"], f"is this {s['old']} again?")
    post = new_post(c, james, s["channel"], "the relay too")["id"]
    got = [(g["ref"], g["category"], g["why"]) for g in suggested(c, james, post, limit=20)]
    assert got[-1] == (s["old"], "CATEGORY_DONE", "named in this channel"), got
    assert all(cat != "CATEGORY_DONE" for _, cat, _ in got[:-1])
    assert s["registry"] not in [r for r, _, _ in got]      # done, and only "relay" in common
    post = new_post(c, james, s["channel"], "did the relay registry ever ship?")["id"]
    got = [(g["ref"], g["category"]) for g in suggested(c, james, post, limit=20)]
    assert (s["registry"], "CATEGORY_DONE") in got and got[-1][1] == "CATEGORY_DONE"


def test_post_tasks_scores():
    """The parts of a score, as post_tasks says them: named in the post beats this channel's task, which beats a
    task posts in the channel have, which beats a ref in the channel."""
    assert post_tasks.NAMED > post_tasks.OWN > post_tasks.LINKED > post_tasks.IN_CHANNEL
    assert post_tasks.LINKED + post_tasks.MORE_LINKS * 3 < post_tasks.OWN
    assert post_tasks.refs("see mb-12, MB-12 and PFE-3; not utf-8x or x-0") == ["MB-12", "PFE-3"]


def test_posts_link_unlink_and_tasks_suggest_as_slash_commands_and_tools(env):  # noqa: F811
    """`/posts link|unlink` and `/tasks suggest` run as their caller (`pointman posts link …` is the same), and agents
    have link_post, unlink_post and suggest_tasks."""
    c, james, scene = env["client"], env["james"], env["scene"]
    s = seeded(c, james, scene)
    post = s["target"]

    def run(group, args, who=james):
        return c.post(f"{NEXT}/commands/{group}:run", headers=who, json={"args": args, "channel": {"id": s["channel"]}})

    r = run("posts", f"link {post} --task {s['relay']}", scene)
    assert r.status_code == 200, r.text
    assert tasks_of(ok(c.get(f"{NEXT}/posts/{post}", headers=james))["post"])[1] == [s["panels"], s["relay"]]
    assert run("posts", f"unlink {post} --task {s['relay']}").status_code == 200
    r = run("tasks", f"suggest --post {post} --limit 1")
    assert r.status_code == 200 and "matches 'singapore'" in r.json()["reply"], r.text
    assert "usage: /posts link" in run("posts", f"link {post}").text

    text, err = call(c, scene, "link_post", post=post, task=s["grade"])
    assert not err and s["grade"] in text, text
    text, err = call(c, scene, "unlink_post", post=post, task=s["grade"])
    assert not err and s["grade"] not in text, text
    text, err = call(c, scene, "link_post", post=post, task="PFE-999")
    assert err and "no task PFE-999" in text, text
    text, err = call(c, scene, "suggest_tasks", post=post, limit=1)
    assert not err and s["relay"] in text and "matches 'singapore'" in text, text


class Meaning:
    """The search service, for suggestions: fixed item hits (id, cosine), what it was asked and how long it may take;
    or down."""

    def __init__(self, hits=(), down=False):
        self.found, self.down, self.asked = list(hits), down, []

    def hits(self, q, kinds, channel_ids, workspace_ids, limit, author_id=None, after=None, before=None,
             timeout=None):
        self.asked.append({"kinds": kinds, "workspaces": workspace_ids, "timeout": timeout})
        if self.down:
            raise httpx.ReadTimeout("slow")
        return [("item", i, s) for i, s in self.found][:limit]


def test_meaning_counts_with_the_service_and_words_do_without_it(env):  # noqa: F811
    """With the search service, a task near the post in meaning is suggested though it shares no word, the service
    asked about items in this workspace with the menu's short wait; one another workspace's would be isn't shown.
    When it doesn't answer, words alone."""
    c, james, scene = env["client"], env["james"], env["scene"]
    s = seeded(c, james, scene)
    iid = {k: int(s["ids"][k][5:]) for k in ("video", "relay")}
    ctx = env["app"].state.ctx
    ctx.search_service = Meaning([(iid["video"], 0.71), (iid["relay"], 0.69), (99999, 0.9)])
    try:
        got = {g["ref"]: g["why"] for g in suggested(c, james, s["target"], limit=20)}
        assert got[s["video"]] == "close to the post in meaning"
        assert ctx.search_service.asked == [{"kinds": ["item"], "workspaces": [1], "timeout": post_tasks.MEANING_WAIT}]
        ctx.search_service = Meaning(down=True)
        got = {g["ref"]: g["why"] for g in suggested(c, james, s["target"], limit=20)}
        assert got.get(s["video"]) != "close to the post in meaning" and got[s["relay"]] == "matches 'singapore'"
    finally:
        ctx.search_service = None
