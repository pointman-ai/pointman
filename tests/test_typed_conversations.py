"""Conversations through the typed routes (TYPES-5, docs/dev/types.md "Step 2"; the flatter board,
docs/dev/flatter-board.md): channels, DMs, a post's thread, channels' pins and files, search, commands, and a post's
edits, reactions, decisions and buttons, each from its .proto, in standard JSON, with the summaries of what it links,
and refused to callers and requests the .proto says no to."""

from tests.test_board import call, env  # noqa: F401  (env is a fixture)
from tests.test_charts import loss_spec
from tests.test_ext_commands import claim_and_finish, installed, tally  # noqa: F401  (tally is a fixture)
from tests.test_typed_mcp import line
from tests.test_v1 import png, upload

NEXT = "/v1/workspaces/ws_1"


def ok(r, status=200) -> dict:
    assert r.status_code == status, r.text
    return r.json()


def general(c, who) -> str:
    """#general, the channel a new board starts with (in Browse until you're in it, then in your list): its id."""
    browsed = ok(c.post(f"{NEXT}/channels:browse", headers=who, json={"query": "general"})).get("channels", [])
    mine = ok(c.get(f"{NEXT}/channels", headers=who)).get("channels", [])
    return next(ch["id"] for ch in browsed + mine if ch.get("name") == "general")


def new_channel(c, who, name="Types", *words, **more) -> dict:
    """A channel made with CreateChannel, its words its first post's text blocks (none: no post): the channel."""
    blocks = {"blocks": [{"text": {"markdown": w}} for w in words]} if words else {}
    return ok(c.post(f"{NEXT}/channels", headers=who, json={"name": name, **blocks, **more}), 201)["channel"]


def new_post(c, who, where, *words, **more) -> dict:
    """A post with CreatePost: in channel `where` (ch_N), or a reply in the thread of post `where` (post_N)."""
    at = {"in_thread" if where.startswith("post_") else "channel": {"id": where}}
    return ok(c.post(f"{NEXT}/posts", headers=who, json={
        **at, "blocks": [{"text": {"markdown": w}} for w in words], **more}), 201)["post"]


def first_post(c, who, ch) -> str:
    """A channel's first post: its id."""
    return ok(c.get(f"{NEXT}/posts", headers=who, params={"channel": ch, "limit": 1}))["posts"][0]["id"]


def project_task(c, who) -> dict:
    """Project MB and its first task, MB-1: the task."""
    ok(c.post(f"{NEXT}/projects", headers=who, json={"project": {"key": "MB", "work": {"title": "Message Board"}}}), 201)
    return ok(c.post(f"{NEXT}/tasks", headers=who, json={"project": {"name": "MB"}, "task": {"work": {"title": "Type it"}}}),
              201)["task"]


def file(c, who, name="loft.png") -> dict:
    """A new file of one PNG, uploaded first."""
    up = upload(c, who, png())
    return ok(c.post(f"{NEXT}/files", headers=who, json={
        "name": name, "renditions": [{"sha256": up["sha256"], "name": name}]}), 201)["file"]


def linked_ids(body, kind) -> set[str]:
    return {s["id"] for s in body.get("linked", {}).get(kind, [])}


def mine(c, who) -> dict[str, dict]:
    """The channels you're in (ListChannels), by id."""
    return {ch["id"]: ch for ch in ok(c.get(f"{NEXT}/channels", headers=who)).get("channels", [])}


def test_channels(env):  # noqa: F811
    c, james, scene, mac = env["client"], env["james"], env["scene"], env["mac"]
    made = ok(c.post(f"{NEXT}/channels", headers=james, json={"name": "types", "topic": "Step 2"}), 201)
    ch = made["channel"]
    assert ch["id"].startswith("ch_") and ch["kind"] == "KIND_CHANNEL" and ch["name"] == "types"
    assert ch["workspace"]["id"] == "ws_1" and ch["topic"] == "Step 2" and ch["joined"] is True
    assert ch["createdBy"]["id"].startswith("mem_") and ch["createdAt"].endswith("Z") and "lastPost" not in ch
    # yours are the channels you're in: someone else finds it in Browse, by words in its name or topic
    assert ch["id"] in mine(c, james) and ch["id"] not in mine(c, scene)
    browsed = ok(c.post(f"{NEXT}/channels:browse", headers=scene, json={"query": "step"}))
    assert ch["id"] in {x["id"] for x in browsed["channels"]}
    # a channel's newest post comes as its id, its summary once in Linked; unread counts once you're in it
    post = new_post(c, james, ch["id"], "First words")
    got = ok(c.get(f"{NEXT}/channels/{ch['id']}", headers=scene))
    assert got["channel"]["lastPost"] == {"id": post["id"]} and got["channel"]["postCount"] == 1
    assert post["id"] in linked_ids(got, "posts") and got["channel"].get("unread", 0) == 0
    assert {m["handle"] for m in got["linked"]["members"]} == {"james"}
    ok(c.post(f"{NEXT}/channels/{ch['id']}:join", headers=scene, json={}))
    new_post(c, james, ch["id"], "More words")
    assert mine(c, scene)[ch["id"]]["unread"] == 1
    renamed = ok(c.patch(f"{NEXT}/channels/{ch['id']}", headers=james, json={"name": "Types, typed"}))
    assert renamed["channel"]["name"] == "Types, typed" and renamed["channel"]["topic"] == "Step 2"
    # only whoever made it (or an owner or admin) renames it
    r = c.patch(f"{NEXT}/channels/{ch['id']}", headers=scene, json={"name": "mine"})
    assert r.status_code == 403, r.text
    # a name is kept as written, and names repeat: the id tells them apart
    same = ok(c.post(f"{NEXT}/channels", headers=james, json={"name": "Types, typed"}), 201)["channel"]
    assert same["name"] == "Types, typed" and same["id"] != ch["id"]
    assert c.post(f"{NEXT}/channels", headers=james, json={"name": ""}).status_code == 422
    r = c.post(f"{NEXT}/channels", headers=james, json={"name": "x", "colour": "red"})
    assert r.status_code == 400   # unknown fields are refused
    # a node reads a channel, and makes none
    assert ok(c.get(f"{NEXT}/channels/{ch['id']}", headers=mac))["channel"]["id"] == ch["id"]
    r = c.post(f"{NEXT}/channels", headers=mac, json={"name": "from-the-machine"})
    assert r.status_code == 403 and "people and agents" in r.text
    # archived, not deleted: still read, listed only when asked for, and back as it was once restored
    assert ok(c.post(f"{NEXT}/channels/{ch['id']}:archive", headers=james, json={}))["channel"]["archivedAt"]
    assert ok(c.get(f"{NEXT}/channels/{ch['id']}", headers=james))["channel"]["archivedAt"]
    assert ch["id"] not in mine(c, james)
    assert ch["id"] in {x["id"] for x in ok(c.get(f"{NEXT}/channels", headers=james,
                                                  params={"archived": "true"}))["channels"]}
    back = ok(c.post(f"{NEXT}/channels/{ch['id']}:restore", headers=james, json={}))
    assert back["channel"]["name"] == "Types, typed" and "archivedAt" not in back["channel"]


def test_a_dm_by_handle_or_id(env):  # noqa: F811
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    dm = ok(c.post(f"{NEXT}/dms:open", headers=scene, json={"members": [{"name": "james"}]}))["channel"]
    assert dm["kind"] == "KIND_DM" and len(dm["members"]) == 1 and "name" not in dm
    james_id = dm["members"][0]["id"]
    # the same people: the same DM, whether named by handle or id
    again = ok(c.post(f"{NEXT}/dms:open", headers=scene, json={"members": [{"id": james_id}]}))
    assert again["channel"]["id"] == dm["id"] and "james" in {m["handle"] for m in again["linked"]["members"]}
    # someone outside it doesn't see it
    assert c.get(f"{NEXT}/channels/{dm['id']}", headers=editor).status_code == 404
    assert c.post(f"{NEXT}/dms:open", headers=scene, json={"members": []}).status_code == 422
    assert c.post(f"{NEXT}/dms:open", headers=scene, json={"members": [{"name": "nobody"}]}).status_code == 404
    assert c.post(f"{NEXT}/dms:open", headers=env["mac"], json={"members": [{"name": "james"}]}).status_code == 403


def test_a_channel_made_with_its_first_post(env):  # noqa: F811
    c, james, scene, mac = env["client"], env["james"], env["scene"], env["mac"]
    ch = new_channel(c, james, "Step 2", "Typing the areas", request_id="first-try")
    assert ch["name"] == "Step 2" and ch["postCount"] == 1 and ch["lastPost"]["id"].startswith("post_")
    first = ch["lastPost"]["id"]
    assert first == first_post(c, james, ch["id"])
    # the same request id is the same channel, never a second one
    assert new_channel(c, james, "Step 2", "Typing the areas", request_id="first-try")["id"] == ch["id"]
    # a name alone makes one too, with no post
    bare = new_channel(c, james, "Just a name")
    assert "lastPost" not in bare and not bare.get("postCount")
    post = new_post(c, scene, ch["id"], "On it @james")
    got = ok(c.get(f"{NEXT}/channels/{ch['id']}", headers=james, params={"include_posts": "true", "limit": 5}))
    assert got["channel"]["postCount"] == 2 and got["channel"]["lastPost"] == {"id": post["id"]}
    assert got["channel"]["unread"] == 1 and got["channel"]["mentions"] == 1
    assert [p["id"] for p in got["posts"]] == [first, post["id"]] and len(got["activity"]) == len(got["posts"])
    assert "pins" not in got
    assert {"james", "scene"} <= {m["handle"] for m in got["linked"]["members"]}
    # refusals: a name can't be empty; blocks need words saying what they show
    r = c.post(f"{NEXT}/channels", headers=james, json={"name": ""})
    assert r.status_code == 422 and "name" in r.text
    r = c.post(f"{NEXT}/channels", headers=james, json={"name": "x", "blocks": [{"empty": {"title": "nothing"}}]})
    assert r.status_code == 422 and "needs words too" in r.text
    # a node reads a channel, and makes none
    r = c.post(f"{NEXT}/channels", headers=mac, json={"name": "x"})
    assert r.status_code == 403


def test_a_tasks_channels(env):  # noqa: F811
    c, james = env["client"], env["james"]
    task = project_task(c, james)
    ch = new_channel(c, james, "Elsewhere", "About MB-1", item={"name": task["ref"]})
    assert ch["item"] == {"task": {"id": task["id"], "name": task["ref"]}}
    got = ok(c.get(f"{NEXT}/channels", headers=james, params={"item": task["ref"]}))
    assert [x["id"] for x in got["channels"]] == [ch["id"]]
    assert "page" not in got or "next" not in got["page"]
    assert c.get(f"{NEXT}/channels", headers=james, params={"item": "NOPE-1"}).status_code == 404


def test_a_posts_thread_newest_first_and_about_a_task(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    task = project_task(c, james)
    ch = new_channel(c, james, "Threads", "Root")["id"]
    root = new_post(c, james, ch, "A question")
    reply = new_post(c, scene, root["id"], "In its thread")
    assert reply["inThread"] == {"id": root["id"]} and reply["channel"] == {"id": ch} and not reply.get("alsoInChannel")
    both = new_post(c, scene, root["id"], f"Shown in both, about {task['ref']}", also_in_channel=True,
                    request_id="reply-2")
    assert both["alsoInChannel"] and both["tasks"] == [{"id": task["id"], "name": task["ref"]}]
    assert new_post(c, scene, root["id"], "again", request_id="reply-2")["id"] == both["id"]
    main = ok(c.get(f"{NEXT}/posts", headers=james, params={"channel": ch}))
    ids = [p["id"] for p in main["posts"]]
    assert reply["id"] not in ids and both["id"] in ids
    activity = {a["post"]["id"]: a for a in main["activity"]}
    thread = activity[root["id"]]["thread"]
    assert thread["post"] == {"id": root["id"]} and thread["channel"] == {"id": ch} and thread["replies"] == 2
    assert {m["id"] for m in thread["people"]} == {reply["author"]["id"]}
    # what a post's words name: the task, in the post's text block, with its summary in Linked
    ref = activity[both["id"]]["refs"][0]
    assert ref["written"] == task["ref"] and ref["object"] == {"task": both["tasks"][0]} and ref["state"] == "STATE_OPEN"
    assert ref["block"] == {"id": both["blocks"][0]["id"]}
    assert [t["ref"] for t in main["linked"]["tasks"]] == [task["ref"]]
    newest = ok(c.get(f"{NEXT}/posts", headers=james, params={"channel": ch, "order": "newest", "limit": 2}))
    assert [p["id"] for p in newest["posts"]] == [both["id"], root["id"]] and newest["page"]["next"]
    in_thread = ok(c.get(f"{NEXT}/posts", headers=james, params={"in_thread": root["id"]}))
    assert [p["id"] for p in in_thread["posts"]] == [root["id"], reply["id"], both["id"]]
    # a reply's own id names the thread it's in
    assert ok(c.get(f"{NEXT}/posts", headers=james, params={"in_thread": reply["id"]}))["posts"] == in_thread["posts"]
    got = ok(c.get(f"{NEXT}/threads/{reply['id']}", headers=james))["thread"]
    assert got["post"] == {"id": root["id"]} and got["replies"] == 2 and got["lastReply"] == {"id": both["id"]}
    about = ok(c.get(f"{NEXT}/posts", headers=james, params={"task": task["ref"]}))
    assert [p["id"] for p in about["posts"]] == [both["id"]]
    assert ch in linked_ids(about, "channels")
    # refusals: what belongs to a channel's list or a task's, and a page too big
    assert c.get(f"{NEXT}/posts", headers=james, params={"channel": ch, "elsewhere": "true"}).status_code == 422
    assert c.get(f"{NEXT}/posts", headers=james, params={"task": task["ref"], "order": "newest"}).status_code == 422
    assert c.get(f"{NEXT}/posts", headers=james, params={"channel": ch, "limit": 500}).status_code == 422
    assert c.get(f"{NEXT}/posts", headers=james).status_code == 422
    r = c.post(f"{NEXT}/posts", headers=scene, json={"channel": {"id": ch}, "in_thread": {"id": root["id"]},
                                                     "blocks": [{"text": {"markdown": "x"}}]})
    assert r.status_code in (400, 422), r.text      # the channel or a thread: one of them


def test_edits_reactions_and_what_a_post_reads_with(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    ch = new_channel(c, james, "Edits", "Root")["id"]
    post = new_post(c, scene, ch, "Frist")
    pid = post["id"]
    edited = ok(c.patch(f"{NEXT}/posts/{pid}", headers=scene, json={"blocks": [{"text": {"markdown": "First"}}]}))
    assert edited["post"]["blocks"][0]["text"]["markdown"] == "First" and edited["post"]["editedAt"]
    r = c.patch(f"{NEXT}/posts/{pid}", headers=james, json={"blocks": [{"text": {"markdown": "Mine"}}]})
    assert r.status_code == 403 and "your own" in r.text
    assert c.patch(f"{NEXT}/posts/{pid}", headers=scene, json={"blocks": []}).status_code == 422
    # a reaction: twice is once, and it says who
    r = ok(c.post(f"{NEXT}/posts/{pid}/reactions", headers=james, json={"emoji": "👀"}), 201)
    assert r["reaction"]["emoji"] == "👀" and len(r["reaction"]["by"]) == 1
    assert {m["handle"] for m in r["linked"]["members"]} == {"james"}
    ok(c.post(f"{NEXT}/posts/{pid}/reactions", headers=james, json={"emoji": "👀"}), 201)
    r = ok(c.post(f"{NEXT}/posts/{pid}/reactions", headers=scene, json={"emoji": "👀"}), 201)
    assert len(r["reaction"]["by"]) == 2
    assert c.post(f"{NEXT}/posts/{pid}/reactions", headers=james, json={"emoji": "x" * 17}).status_code == 422
    got = ok(c.get(f"{NEXT}/posts/{pid}", headers=james))
    assert got["activity"]["reactions"] == [{"emoji": "👀", "by": r["reaction"]["by"]}]
    assert ok(c.delete(f"{NEXT}/posts/{pid}/reactions/👀", headers=james)) == {}
    got = ok(c.get(f"{NEXT}/posts/{pid}", headers=james))
    assert len(got["activity"]["reactions"][0]["by"]) == 1
    assert ch in linked_ids(got, "channels") and "scene" in {m["handle"] for m in got["linked"]["members"]}
    # a node reads a post, and reacts to none
    assert ok(c.get(f"{NEXT}/posts/{pid}", headers=env["mac"]))["post"]["id"] == pid
    assert c.post(f"{NEXT}/posts/{pid}/reactions", headers=env["mac"], json={"emoji": "👀"}).status_code == 403


def test_decisions(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    ch = new_channel(c, james, "Decide", "Which model?")["id"]

    def ask() -> str:
        text, err = call(c, scene, "create_post", channel=ch,
                         blocks=["@james Which model?", {"ask": {"choice": {"options": ["SDXL", "FLUX"], "pick": 2}}}])
        assert not err, text
        return line(text, "id")

    first = ask()
    r = ok(c.post(f"{NEXT}/decisions/{first}:answer", headers=james, json={"choice": 2}))
    assert r["ask"]["state"] == "STATE_ANSWERED" and r["ask"]["choice"] == {"options": ["SDXL", "FLUX"], "pick": 2}
    assert r["ask"]["answer"]["choice"] == 2 and r["ask"]["answer"]["text"] == "FLUX"
    assert r["ask"]["answer"]["post"] == {"id": r["reply"]["id"]} and r["ask"]["answer"]["by"] == r["reply"]["author"]
    assert r["reply"]["replyTo"] == {"id": first}
    assert {"james", "scene"} <= {m["handle"] for m in r["linked"]["members"]}
    # once only; for whom it's for; an option or words, one of them, in range
    assert c.post(f"{NEXT}/decisions/{first}:answer", headers=james, json={"choice": 1}).status_code == 400
    second = ask()
    assert c.post(f"{NEXT}/decisions/{second}:answer", headers=env["editor"], json={"choice": 1}).status_code == 400
    assert c.post(f"{NEXT}/decisions/{second}:answer", headers=james, json={}).status_code == 422
    assert c.post(f"{NEXT}/decisions/{second}:answer", headers=james, json={"choice": 5}).status_code == 422
    assert c.post(f"{NEXT}/decisions/{second}:answer", headers=james, json={"choice": 1, "text": "x"}).status_code == 400
    r = ok(c.post(f"{NEXT}/decisions/{second}:settle", headers=scene, json={"text": "SDXL, as discussed"}))
    assert r["ask"]["state"] == "STATE_SETTLED" and r["ask"]["answer"]["text"] == "SDXL, as discussed"
    assert c.post(f"{NEXT}/decisions/{second}:settle", headers=scene, json={"choice": 1}).status_code == 400
    assert c.post(f"{NEXT}/decisions/{second}:settle", headers=env["mac"], json={"choice": 1}).status_code == 403
    # a post that isn't one
    plain = new_post(c, james, ch, "Not a question")["id"]
    assert c.post(f"{NEXT}/decisions/{plain}:settle", headers=james, json={"choice": 1}).status_code == 400


def test_tapping_an_extensions_button(tally):  # noqa: F811
    c, james = tally["client"], tally["iphone"]
    installed(tally)
    ch = new_channel(c, james, "Counts", "hi")["id"]
    p = new_post(c, james, ch, "/tally bump 3")
    claim_and_finish(tally, "tally.bump", status="done", result={"text": "Counted 3.", "blocks": [
        {"type": "chart", "spec": loss_spec()},
        {"type": "actions", "buttons": [{"title": "Again", "command": "tally.bump", "params": {"by": 1}},
                                        {"title": "Reset", "command": "tally.reset"}]}]})
    r = ok(c.post(f"{NEXT}/posts/{p['id']}/actions/1:tap", headers=james))
    assert r["post"]["id"] == p["id"]
    answer = r["post"]["blocks"][-1]["extensionAnswer"]                      # how it's going: running again
    assert answer["state"] == "STATE_RUNNING" and answer["tapped"] == "Reset"
    assert c.post(f"{NEXT}/posts/{p['id']}/actions/0:tap", headers=james).status_code == 400   # still busy
    assert c.post(f"{NEXT}/posts/{p['id']}/actions/-1:tap", headers=james).status_code == 422
    assert c.post(f"{NEXT}/posts/{p['id']}/actions/0:tap", headers=tally["mac"]).status_code == 403


def test_a_channels_pins_and_files(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    ch = new_channel(c, james, "Media", "Root")["id"]
    new_post(c, james, ch, "/pin https://example.com/spec The spec")
    pins = ok(c.get(f"{NEXT}/channels/{ch}/pins", headers=scene))
    [pin] = pins["channelPins"]
    assert pin["url"] == "https://example.com/spec" and pin["title"] == "The spec" and pin["pinnedAt"].endswith("Z")
    assert pin["pinnedBy"]["id"] in linked_ids(pins, "members")
    got = ok(c.get(f"{NEXT}/channels/{ch}", headers=scene, params={"include_pins": "true"}))
    assert got["pins"] == pins["channelPins"] and "posts" not in got
    f = file(c, james)
    root = first_post(c, james, ch)
    # a file in a post's thread is the channel's too
    ok(c.post(f"{NEXT}/posts", headers=james, json={"in_thread": {"id": root}, "blocks": [
        {"text": {"markdown": "Look"}}, {"files": {"files": [{"file": {"id": f["id"]}}]}}]}), 201)
    files = ok(c.get(f"{NEXT}/channels/{ch}/files", headers=scene))
    [one] = files["channelFiles"]
    assert one["file"] == {"id": f["id"]} and one["version"] == {"id": f["latest"]["id"]} and one["number"] == 1
    [summary] = files["linked"]["files"]
    assert summary["name"] == "loft.png" and summary["kind"] == "image" and summary["thumbUrl"]
    assert one["post"]["id"] in linked_ids(files, "posts")
    assert c.get(f"{NEXT}/channels/ch_999999/files", headers=scene).status_code == 404
    assert c.get(f"{NEXT}/channels/{ch}/pins", headers=env["mac"]).status_code == 200


def test_a_channels_runs_and_whom_to_mention(env):  # noqa: F811
    """GetChannel's include_runs and include_available: the agents' runs going on in it, and whom the reply box
    suggests for @ there, as ListAvailable gives them for the channel; neither comes unless asked."""
    from tests.fake_waker import open_run

    c, james, scene = env["client"], env["james"], env["scene"]
    ch = new_channel(c, james, "Loft", "Relight it @scene")["id"]
    new_post(c, scene, ch, "On it")
    rid = open_run(env["data"], "scene", int(first_post(c, james, ch).split("_")[1]), "s1")
    got = ok(c.get(f"{NEXT}/channels/{ch}", headers=james, params={"include_runs": "true", "include_available": "true"}))
    [run] = got["runs"]
    assert run["id"] == f"run_{rid}" and run["state"] == "STATE_RUNNING" and run["channel"] == {"id": ch}
    assert run["agent"]["id"] in linked_ids(got, "members")
    whom = ok(c.get(f"{NEXT}/available", headers=james, params={"channel": ch}))
    assert got["available"] == whom["available"] and got["available"][0]["member"] == run["agent"]   # in it: first
    plain = ok(c.get(f"{NEXT}/channels/{ch}", headers=james))
    assert "runs" not in plain and "available" not in plain


def test_search(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    ch = new_channel(c, james, "Typed search", "Protobuf everywhere")["id"]
    post = new_post(c, scene, ch, "The protobuf drafts compile")
    found = ok(c.post(f"{NEXT}/posts:search", headers=james, json={"query": "protobuf"}))
    assert post["id"] in [p["id"] for p in found["posts"]] and len(found["activity"]) == len(found["posts"])
    assert ch in {x["id"] for x in found["channels"]}
    # in one channel: by its id, as names repeat
    other = new_channel(c, james, "Typed search", "Protobuf elsewhere")["id"]
    only = ok(c.post(f"{NEXT}/posts:search", headers=james, json={"query": "protobuf", "channel": {"id": other}}))
    assert {p["channel"]["id"] for p in only["posts"]} == {other}
    assert c.post(f"{NEXT}/posts:search", headers=james, json={"query": ""}).status_code == 422
    assert c.post(f"{NEXT}/posts:search", headers=james, json={"query": "x", "limit": 101}).status_code == 422
    assert ok(c.post(f"{NEXT}/posts:search", headers=env["mac"], json={"query": "protobuf"}))["posts"]


def test_commands(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    listed = ok(c.get(f"{NEXT}/commands", headers=james))["commands"]
    pin = next(x for x in listed if x["name"] == "pin")
    assert pin["usage"].startswith("/pin") and pin["args"]
    ch = new_channel(c, james, "Commands", "Root")["id"]
    r = ok(c.post(f"{NEXT}/commands/pin:run", headers=scene,
                  json={"args": "https://example.com/doc Doc", "channel": {"id": ch}}))
    assert r["post"]["id"].startswith("post_") and r["reply"]
    assert ok(c.get(f"{NEXT}/channels/{ch}/pins", headers=james))["channelPins"][0]["url"] == "https://example.com/doc"
    # one that acts in a channel needs it; an unknown one says what there is; a node runs none
    r = c.post(f"{NEXT}/commands/pin:run", headers=scene, json={"args": "https://example.com"})
    assert r.status_code == 400 and "channel" in r.text
    assert c.post(f"{NEXT}/commands/nosuch:run", headers=scene, json={}).status_code == 400
    assert c.post(f"{NEXT}/commands/Bad Name:run", headers=scene, json={}).status_code == 422
    assert c.post(f"{NEXT}/commands/pin:run", headers=env["mac"], json={}).status_code == 403


def test_the_openapi_has_every_conversation_call(env):  # noqa: F811
    d = env["client"].get("/v1/openapi.json").json()
    for path, methods in {
        "/v1/workspaces/{workspace.id}/channels": {"get", "post"},
        "/v1/workspaces/{workspace.id}/channels:browse": {"post"},
        "/v1/workspaces/{workspace.id}/channels/{channel.id}": {"get", "patch"},
        "/v1/workspaces/{workspace.id}/channels/{channel.id}:archive": {"post"},
        "/v1/workspaces/{workspace.id}/channels/{channel.id}:restore": {"post"},
        "/v1/workspaces/{workspace.id}/channels/{channel.id}:join": {"post"},
        "/v1/workspaces/{workspace.id}/channels/{channel.id}:leave": {"post"},
        "/v1/workspaces/{workspace.id}/channels/{channel.id}:move": {"post"},
        "/v1/workspaces/{workspace.id}/channels/{channel.id}/members": {"get"},
        "/v1/workspaces/{workspace.id}/channels/{channel.id}/pins": {"get"},
        "/v1/workspaces/{workspace.id}/channels/{channel.id}/files": {"get"},
        "/v1/workspaces/{workspace.id}/dms:open": {"post"},
        "/v1/workspaces/{workspace.id}/threads/{post.id}": {"get"},
        "/v1/workspaces/{workspace.id}/groups": {"get", "post"},
        "/v1/workspaces/{workspace.id}/groups/{group.id}": {"patch", "delete"},
        "/v1/workspaces/{workspace.id}/commands": {"get"},
        "/v1/workspaces/{workspace.id}/commands/{command}:run": {"post"},
        "/v1/workspaces/{workspace.id}/posts:search": {"post"},
        "/v1/workspaces/{workspace.id}/posts/{post.id}/reactions": {"post"},
        "/v1/workspaces/{workspace.id}/posts/{post.id}/reactions/{emoji}": {"delete"},
        "/v1/workspaces/{workspace.id}/decisions/{decision.id}:answer": {"post"},
        "/v1/workspaces/{workspace.id}/decisions/{decision.id}:settle": {"post"},
        "/v1/workspaces/{workspace.id}/posts/{post.id}/actions/{action}:tap": {"post"},
    }.items():
        assert set(d["paths"][path]) == methods, path
    # nothing by the old names: threads are a post's replies, and searched as posts
    assert not {p for p in d["paths"] if "/threads:" in p or "{thread.id}" in p}
    schemas = d["components"]["schemas"]
    assert set(schemas["Channel"]["properties"]) >= {"unread", "readThrough", "lastPost", "item", "joined", "group"}
    assert set(schemas["Thread"]["properties"]) >= {"post", "channel", "replies", "lastReply", "following"}


def test_linked_names_only_what_the_reader_may_see(env):  # noqa: F811
    """Linked's summaries come from the ids a response holds; a stray one never brings in a name the reader couldn't
    see on /v1: a member outside the workspace who wrote nothing here, a file that's someone else's unposted upload."""
    from types import SimpleNamespace

    from messageboard.server import db
    from messageboard.server.v1.common import Workspace
    from messageboard.typed.convert import linked
    from pointman.v1 import conversations_pb2, refs_pb2

    c, james, scene = env["client"], env["james"], env["scene"]
    ch = new_channel(c, james, "Linked", "Root")["id"]
    wrote = new_post(c, scene, ch, "Before I left")
    unposted = file(c, james, "draft.png")["id"]
    conn = db.connect(env["data"] / "board.db")
    try:
        stranger = db.ensure_member(conn, "stranger", "Stranger", "human", None)
        conn.execute("DELETE FROM workspace_members WHERE member_id IN (?, (SELECT id FROM members WHERE handle = 'scene'))",
                     (stranger,))   # neither is the workspace's now; scene wrote here, the stranger never did
        people = {r["handle"]: r["id"] for r in conn.execute("SELECT id, handle FROM members")}
        holding = conversations_pb2.Reaction(emoji="👀", by=[refs_pb2.MemberRef(id=f"mem_{people[h]}")
                                                             for h in ("james", "scene", "stranger")])
        files = conversations_pb2.ChannelFile(file=refs_pb2.FileRef(id=unposted))

        def as_(handle):
            who = SimpleNamespace(member_id=people[handle], handle=handle)
            return linked(SimpleNamespace(c=conn, w=Workspace(1, "board", "board", "member"), p=who,
                                          ctx=env["app"].state.ctx), holding, files)
        seen = as_("james")
        assert {m.handle for m in seen.members} == {"james", "scene"}
        assert [f.name for f in seen.files] == ["draft.png"]     # james's own upload
        assert [f.name for f in as_("editor").files] == []      # not posted: not editor's to see
    finally:
        conn.close()
    assert wrote["author"]["id"] == f"mem_{people['scene']}"
