"""Conversations through the typed routes (TYPES-5, docs/dev/types.md "Step 2"): channels, DMs, threads, their pins
and files, search, commands, and a post's edits, reactions, decisions and buttons, each under /next from its .proto,
in standard JSON, with the summaries of what it links, and refused to callers and requests the .proto says no to."""

from tests.test_board import call, channel_id, env  # noqa: F401  (env is a fixture)
from tests.test_charts import loss_spec
from tests.test_ext_commands import claim_and_finish, installed, tally  # noqa: F401  (tally is a fixture)
from tests.test_typed_mcp import line
from tests.test_v1 import png, upload

NEXT = "/next/v1/workspaces/ws_1"


def ok(r, status=200) -> dict:
    assert r.status_code == status, r.text
    return r.json()


def general(c, who) -> str:
    return f"ch_{channel_id(c, who, 'general')}"


def new_thread(c, who, title="Types", *words, channel=None, **more) -> dict:
    return ok(c.post(f"{NEXT}/threads", headers=who, json={
        "channel": {"value": channel or general(c, who)}, "title": title,
        "blocks": [{"text": {"markdown": w}} for w in words], **more}), 201)["thread"]


def new_post(c, who, thr, *words, **more) -> dict:
    return ok(c.post(f"{NEXT}/posts", headers=who, json={
        "thread": {"value": thr}, "blocks": [{"text": {"markdown": w}} for w in words], **more}), 201)["post"]


def linked_ids(body, kind) -> set[str]:
    return {s["id"]["value"] for s in body.get("linked", {}).get(kind, [])}


def test_channels_and_dms(env):  # noqa: F811
    c, james, scene, mac = env["client"], env["james"], env["scene"], env["mac"]
    made = ok(c.post(f"{NEXT}/channels", headers=james, json={"name": "types", "topic": "Step 2"}), 201)
    ch = made["channel"]
    assert ch["id"]["value"].startswith("ch_") and ch["kind"] == "KIND_CHANNEL" and ch["name"] == "types"
    assert ch["workspace"] == {"value": "ws_1"} and ch["topic"] == "Step 2"
    listed = ok(c.get(f"{NEXT}/channels", headers=scene))
    assert {"general", "types"} <= {x.get("name") for x in listed["channels"]}
    # a channel's newest post and thread come as ids, their summaries once in Linked
    thr = new_thread(c, james, "Opening", "First words", channel=ch["id"]["value"])
    got = ok(c.get(f"{NEXT}/channels/{ch['id']['value']}", headers=scene))
    assert got["channel"]["latestThread"] == thr["id"] and got["channel"]["threadCount"] == 1
    assert got["channel"]["unread"] == 1
    assert thr["id"]["value"] in linked_ids(got, "threads")
    assert {m["handle"] for m in got["linked"]["members"]} == {"james"}
    renamed = ok(c.patch(f"{NEXT}/channels/{ch['id']['value']}", headers=james, json={"name": "types-two"}))
    assert renamed["channel"]["name"] == "types-two"
    # only whoever made it (or an owner or admin) renames it; a name is checked on the way in
    r = c.patch(f"{NEXT}/channels/{ch['id']['value']}", headers=scene, json={"name": "mine"})
    assert r.status_code == 403, r.text
    r = c.post(f"{NEXT}/channels", headers=james, json={"name": "Not A Name"})
    assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == "name"
    r = c.post(f"{NEXT}/channels", headers=james, json={"name": "x", "colour": "red"})
    assert r.status_code == 400   # unknown fields are refused
    # a node reads channels, as on /v1, and makes none
    assert ok(c.get(f"{NEXT}/channels", headers=mac))["channels"]
    r = c.post(f"{NEXT}/channels", headers=mac, json={"name": "from-the-machine"})
    assert r.status_code == 403 and "people and agents" in r.text
    assert ok(c.delete(f"{NEXT}/channels/{ch['id']['value']}", headers=james)) == {}
    assert c.get(f"{NEXT}/channels/{ch['id']['value']}", headers=james).status_code == 404
    back = ok(c.post(f"{NEXT}/channels/{ch['id']['value']}:restore", headers=james))
    assert back["channel"]["name"] == "types-two"


def test_a_dm_by_handle_or_id(env):  # noqa: F811
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    dm = ok(c.post(f"{NEXT}/dms:open", headers=scene, json={"members": [{"handle": "@james"}]}))["channel"]
    assert dm["kind"] == "KIND_DM" and len(dm["members"]) == 1
    james_id = dm["members"][0]
    # the same people: the same DM, whether named by handle or id
    again = ok(c.post(f"{NEXT}/dms:open", headers=scene, json={"members": [{"id": james_id}]}))
    assert again["channel"]["id"] == dm["id"] and "james" in {m["handle"] for m in again["linked"]["members"]}
    # someone outside it doesn't see it
    assert c.get(f"{NEXT}/channels/{dm['id']['value']}", headers=editor).status_code == 404
    assert c.post(f"{NEXT}/dms:open", headers=scene, json={"members": []}).status_code == 422
    assert c.post(f"{NEXT}/dms:open", headers=scene, json={"members": [{"handle": "nobody"}]}).status_code == 404
    assert c.post(f"{NEXT}/dms:open", headers=env["mac"], json={"members": [{"handle": "james"}]}).status_code == 403


def test_threads(env):  # noqa: F811
    c, james, scene, mac = env["client"], env["james"], env["scene"], env["mac"]
    thr = new_thread(c, james, "Step 2", "Typing the areas", request_id="first-try")
    assert thr["title"] == "Step 2" and thr["preview"] == "Typing the areas" and thr["channel"]["value"].startswith("ch_")
    assert thr["startedBy"]["value"].startswith("mem_") and thr["createdAt"].endswith("Z")
    # the same request id is the same thread, never a second one
    assert new_thread(c, james, "Step 2", "Typing the areas", request_id="first-try")["id"] == thr["id"]
    # a title alone starts one too
    bare = new_thread(c, james, "Just a title")
    assert "preview" not in bare
    tid = thr["id"]["value"]
    post = new_post(c, scene, tid, "On it @james")
    got = ok(c.get(f"{NEXT}/threads/{tid}", headers=james, params={"include_posts": "true", "limit": 5}))
    assert got["thread"]["replies"] == 1 and got["thread"]["lastPost"] == post["id"]
    assert got["thread"]["unread"] == 1 and got["thread"]["mentions"] == 1
    assert [p["id"] for p in got["posts"]][-1] == post["id"] and len(got["activity"]) == len(got["posts"])
    assert "pins" not in got
    assert {"james", "scene"} <= {m["handle"] for m in got["linked"]["members"]}
    # its channel's threads, newest activity first, paged
    page = ok(c.get(f"{NEXT}/threads", headers=scene, params={"channel": general(c, james), "limit": 1}))
    assert len(page["threads"]) == 1 and page["page"]["next"]
    more = ok(c.get(f"{NEXT}/threads", headers=scene, params={"channel": general(c, james), "after": page["page"]["next"]}))
    assert tid in {t["id"]["value"] for t in page["threads"] + more["threads"]}
    renamed = ok(c.patch(f"{NEXT}/threads/{tid}", headers=james, json={"title": "Step 2, typed"}))
    assert renamed["thread"]["title"] == "Step 2, typed"
    # refusals: an agent renames only what it started; a title can't be empty; blocks need words saying what they show
    r = c.patch(f"{NEXT}/threads/{tid}", headers=scene, json={"title": "Mine"})
    assert r.status_code == 400 and "only whoever started" in r.text   # (/v1's words and status)
    r = c.post(f"{NEXT}/threads", headers=james, json={"channel": {"value": general(c, james)}, "title": ""})
    assert r.status_code == 422 and "title" in r.text
    r = c.post(f"{NEXT}/threads", headers=james, json={"channel": {"value": general(c, james)}, "title": "x",
                                                       "blocks": [{"empty": {"title": "nothing"}}]})
    assert r.status_code == 422 and "needs words too" in r.text
    assert c.get(f"{NEXT}/threads", headers=james).status_code == 422          # a channel or a project, one
    # a node reads a thread, and starts none
    assert ok(c.get(f"{NEXT}/threads/{tid}", headers=mac))["thread"]["id"]["value"] == tid
    r = c.post(f"{NEXT}/threads", headers=mac, json={"channel": {"value": general(c, james)}, "title": "x"})
    assert r.status_code == 403


def test_a_projects_threads(env):  # noqa: F811
    c, james = env["client"], env["james"]
    ok(c.post("/v1/workspaces/ws_1/items", json={"level": "project", "title": "Message Board", "key": "MB"},
              headers=james), 201)
    task = ok(c.post("/v1/workspaces/ws_1/items", json={"level": "task", "title": "Type it", "parent": "MB"},
                     headers=james), 201)
    thr = new_thread(c, james, "Elsewhere", "About MB-1", task={"ref": task["ref"]})
    assert thr["item"] == {"task": {"value": f"task_{task['id'].split('_')[1]}"}}
    got = ok(c.get(f"{NEXT}/threads", headers=james, params={"project": "MB"}))
    assert thr["id"] in [t["id"] for t in got["threads"]]
    assert "page" not in got or "next" not in got["page"]
    assert c.get(f"{NEXT}/threads", headers=james, params={"project": "NOPE"}).status_code == 404


def test_posts_in_side_threads_newest_first_and_about_a_task(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    ok(c.post("/v1/workspaces/ws_1/items", json={"level": "project", "title": "Message Board", "key": "MB"},
              headers=james), 201)
    task = ok(c.post("/v1/workspaces/ws_1/items", json={"level": "task", "title": "Type it", "parent": "MB"},
                     headers=james), 201)
    tid = new_thread(c, james, "Side threads", "Root")["id"]["value"]
    root = new_post(c, james, tid, "A question")
    side = new_post(c, scene, tid, "In its side thread", side_of=root["id"])
    assert side["sideOf"] == root["id"] and not side.get("alsoInThread")
    both = new_post(c, scene, tid, f"Shown in both, about {task['ref']}", side_of=root["id"], also_in_thread=True,
                    request_id="side-2")
    assert both["alsoInThread"] and both["about"] == [{"task": {"value": f"task_{task['id'].split('_')[1]}"}}]
    assert new_post(c, scene, tid, "again", side_of=root["id"], request_id="side-2")["id"] == both["id"]
    main = ok(c.get(f"{NEXT}/posts", headers=james, params={"thread": tid}))
    ids = [p["id"]["value"] for p in main["posts"]]
    assert side["id"]["value"] not in ids and both["id"]["value"] in ids
    activity = {a["post"]["value"]: a for a in main["activity"]}
    assert activity[root["id"]["value"]]["side"]["count"] == 2
    assert {m["value"] for m in activity[root["id"]["value"]]["side"]["people"]} == {side["author"]["value"]}
    # what a post's words name: the task, in the post's text block, with its summary in Linked
    ref = activity[both["id"]["value"]]["refs"][0]
    assert ref["written"] == task["ref"] and ref["object"] == both["about"][0] and ref["state"] == "STATE_OPEN"
    assert ref["block"] == both["blocks"][0]["id"]
    assert [t["ref"] for t in main["linked"]["tasks"]] == [task["ref"]]
    newest = ok(c.get(f"{NEXT}/posts", headers=james, params={"thread": tid, "order": "newest", "limit": 2}))
    assert [p["id"] for p in newest["posts"]] == [both["id"], root["id"]] and newest["page"]["next"]
    in_side = ok(c.get(f"{NEXT}/posts", headers=james, params={"thread": tid, "side_of": root["id"]["value"]}))
    assert [p["id"] for p in in_side["posts"]] == [root["id"], side["id"], both["id"]]
    about = ok(c.get(f"{NEXT}/posts", headers=james, params={"task": task["ref"]}))
    assert [p["id"] for p in about["posts"]] == [both["id"]]
    assert tid in linked_ids(about, "threads")
    # refusals: what belongs to a thread's list or a task's, and a page too big
    assert c.get(f"{NEXT}/posts", headers=james, params={"thread": tid, "elsewhere": "true"}).status_code == 422
    assert c.get(f"{NEXT}/posts", headers=james, params={"task": task["ref"], "order": "newest"}).status_code == 422
    assert c.get(f"{NEXT}/posts", headers=james, params={"thread": tid, "limit": 500}).status_code == 422
    assert c.get(f"{NEXT}/posts", headers=james).status_code == 422
    r = c.post(f"{NEXT}/posts", headers=scene, json={"thread": {"value": tid}, "blocks": [{"text": {"markdown": "x"}}],
                                                     "sideOf": {"value": side["id"]["value"]}})
    assert r.status_code == 422 and "one level deep" in r.text


def test_edits_reactions_and_what_a_post_reads_with(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    tid = new_thread(c, james, "Edits", "Root")["id"]["value"]
    post = new_post(c, scene, tid, "Frist")
    pid = post["id"]["value"]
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
    assert tid in linked_ids(got, "threads") and "scene" in {m["handle"] for m in got["linked"]["members"]}
    # a node reads a post, and reacts to none
    assert ok(c.get(f"{NEXT}/posts/{pid}", headers=env["mac"]))["post"]["id"]["value"] == pid
    assert c.post(f"{NEXT}/posts/{pid}/reactions", headers=env["mac"], json={"emoji": "👀"}).status_code == 403


def test_decisions(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    tid = new_thread(c, james, "Decide", "Which model?")["id"]["value"]

    def ask() -> str:
        text, err = call(c, scene, "create_post", thread=tid,
                         blocks=["@james Which model?", {"ask": {"choice": {"options": ["SDXL", "FLUX"], "pick": 2}}}])
        assert not err, text
        return line(text, "id")

    first = ask()
    r = ok(c.post(f"{NEXT}/decisions/{first}:answer", headers=james, json={"choice": 2}))
    assert r["ask"]["state"] == "STATE_ANSWERED" and r["ask"]["choice"] == {"options": ["SDXL", "FLUX"], "pick": 2}
    assert r["ask"]["answer"]["choice"] == 2 and r["ask"]["answer"]["text"] == "FLUX"
    assert r["ask"]["answer"]["post"] == r["reply"]["id"] and r["ask"]["answer"]["by"] == r["reply"]["author"]
    assert r["reply"]["replyTo"] == {"value": first}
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
    plain = new_post(c, james, tid, "Not a question")["id"]["value"]
    assert c.post(f"{NEXT}/decisions/{plain}:settle", headers=james, json={"choice": 1}).status_code == 400


def test_tapping_an_extensions_button(tally):  # noqa: F811
    c, james = tally["client"], tally["iphone"]
    installed(tally)
    general_id = general(c, tally["james"])
    tid = ok(c.post(f"/v1/workspaces/ws_1/channels/{general_id}/threads", headers=james,
                    json={"title": "Counts", "text": "hi"}), 201)["id"]
    p = ok(c.post(f"/v1/workspaces/ws_1/threads/{tid}/posts", json={"text": "/tally bump 3"}, headers=james), 201)
    claim_and_finish(tally, "tally.bump", status="done", result={"text": "Counted 3.", "blocks": [
        {"type": "chart", "spec": loss_spec()},
        {"type": "actions", "buttons": [{"title": "Again", "command": "tally.bump", "params": {"by": 1}},
                                        {"title": "Reset", "command": "tally.reset"}]}]})
    r = ok(c.post(f"{NEXT}/posts/{p['id']}/actions/1:tap", headers=james))
    assert r["post"]["id"] == {"value": p["id"]}
    answer = r["post"]["blocks"][-1]["extensionAnswer"]                      # how it's going: running again
    assert answer["state"] == "STATE_RUNNING" and answer["tapped"] == "Reset"
    assert c.post(f"{NEXT}/posts/{p['id']}/actions/0:tap", headers=james).status_code == 400   # still busy
    assert c.post(f"{NEXT}/posts/{p['id']}/actions/-1:tap", headers=james).status_code == 422
    assert c.post(f"{NEXT}/posts/{p['id']}/actions/0:tap", headers=tally["mac"]).status_code == 403


def test_a_threads_pins_and_files(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    tid = new_thread(c, james, "Media", "Root")["id"]["value"]
    ok(c.post(f"/v1/workspaces/ws_1/threads/{tid}/posts", headers=james,
              json={"text": "/pin https://example.com/spec The spec"}), 201)
    pins = ok(c.get(f"{NEXT}/threads/{tid}/pins", headers=scene))
    [pin] = pins["threadPins"]
    assert pin["url"] == "https://example.com/spec" and pin["title"] == "The spec" and pin["pinnedAt"].endswith("Z")
    assert pin["pinnedBy"]["value"] in linked_ids(pins, "members")
    got = ok(c.get(f"{NEXT}/threads/{tid}", headers=scene, params={"include_pins": "true"}))
    assert got["pins"] == pins["threadPins"] and "posts" not in got
    up = upload(c, james, png())
    f = ok(c.post("/v1/workspaces/ws_1/files", headers=james, json={
        "name": "loft.png", "renditions": [{"sha256": up["sha256"], "name": "loft.png"}]}), 201)
    ok(c.post(f"/v1/workspaces/ws_1/threads/{tid}/posts", headers=james, json={"text": "Look", "files": [f["id"]]}), 201)
    files = ok(c.get(f"{NEXT}/threads/{tid}/files", headers=scene))
    [one] = files["threadFiles"]
    assert one["file"] == {"value": f["id"]} and one["version"] == {"value": f["latest"]["id"]} and one["number"] == 1
    [summary] = files["linked"]["files"]
    assert summary["name"] == "loft.png" and summary["kind"] == "image" and summary["thumbUrl"]
    assert one["post"]["value"] in linked_ids(files, "posts")
    assert c.get(f"{NEXT}/threads/thr_999999/files", headers=scene).status_code == 404
    assert c.get(f"{NEXT}/threads/{tid}/pins", headers=env["mac"]).status_code == 200


def test_a_threads_runs_and_whom_to_mention(env):  # noqa: F811
    """GetThread's include_runs and include_available: the agents' runs going on in it, and whom the reply box
    suggests for @ there, as ListAvailable gives them for the thread; neither comes unless asked."""
    from tests.fake_waker import open_run

    c, james, scene = env["client"], env["james"], env["scene"]
    tid = new_thread(c, james, "Loft", "Relight it @scene")["id"]["value"]
    new_post(c, scene, tid, "On it")
    rid = open_run(env["data"], "scene", int(tid.split("_")[1]), "s1")
    got = ok(c.get(f"{NEXT}/threads/{tid}", headers=james, params={"include_runs": "true", "include_available": "true"}))
    [run] = got["runs"]
    assert run["id"] == {"value": f"run_{rid}"} and run["state"] == "STATE_RUNNING" and run["thread"] == {"value": tid}
    assert run["agent"]["value"] in linked_ids(got, "members")
    whom = ok(c.get(f"{NEXT}/available", headers=james, params={"thread": tid, "channel": general(c, james)}))
    assert got["available"] == whom["available"] and got["available"][0]["member"] == run["agent"]   # in it: first
    plain = ok(c.get(f"{NEXT}/threads/{tid}", headers=james))
    assert "runs" not in plain and "available" not in plain


def test_search(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    tid = new_thread(c, james, "Typed search", "Protobuf everywhere")["id"]["value"]
    post = new_post(c, scene, tid, "The protobuf drafts compile")
    found = ok(c.post(f"{NEXT}/posts:search", headers=james, json={"query": "protobuf"}))
    assert post["id"] in [p["id"] for p in found["posts"]] and len(found["activity"]) == len(found["posts"])
    assert tid in {t["id"]["value"] for t in found["threads"]}
    ranked = ok(c.post(f"{NEXT}/threads:search", headers=james, json={"query": "protobuf", "kinds": ["KIND_THREAD"]}))
    assert ranked["hits"] and ranked["hits"][0]["thread"]["id"]["value"] == tid and ranked["hits"][0]["score"] > 0
    assert c.post(f"{NEXT}/posts:search", headers=james, json={"query": ""}).status_code == 422
    assert c.post(f"{NEXT}/threads:search", headers=james, json={"query": "x", "limit": 101}).status_code == 422
    assert ok(c.post(f"{NEXT}/posts:search", headers=env["mac"], json={"query": "protobuf"}))["posts"]


def test_commands(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    listed = ok(c.get(f"{NEXT}/commands", headers=james))["commands"]
    pin = next(x for x in listed if x["name"] == "pin")
    assert pin["usage"].startswith("/pin") and pin["args"]
    tid = new_thread(c, james, "Commands", "Root")["id"]["value"]
    r = ok(c.post(f"{NEXT}/commands/pin:run", headers=scene,
                  json={"args": "https://example.com/doc Doc", "thread": {"value": tid}}))
    assert r["post"]["value"].startswith("post_") and r["reply"]
    assert ok(c.get(f"{NEXT}/threads/{tid}/pins", headers=james))["threadPins"][0]["url"] == "https://example.com/doc"
    # one that acts in a thread needs it; an unknown one says what there is; a node runs none
    r = c.post(f"{NEXT}/commands/pin:run", headers=scene, json={"args": "https://example.com"})
    assert r.status_code == 400 and "thread" in r.text
    assert c.post(f"{NEXT}/commands/nosuch:run", headers=scene, json={}).status_code == 400
    assert c.post(f"{NEXT}/commands/Bad Name:run", headers=scene, json={}).status_code == 422
    assert c.post(f"{NEXT}/commands/pin:run", headers=env["mac"], json={}).status_code == 403


def test_the_openapi_has_every_conversation_call(env):  # noqa: F811
    d = env["client"].get("/next/openapi.json").json()
    for path, methods in {
        "/v1/workspaces/{workspace}/channels": {"get", "post"},
        "/v1/workspaces/{workspace}/channels/{channel}": {"get", "patch", "delete"},
        "/v1/workspaces/{workspace}/channels/{channel}:restore": {"post"},
        "/v1/workspaces/{workspace}/dms:open": {"post"},
        "/v1/workspaces/{workspace}/threads": {"get", "post"},
        "/v1/workspaces/{workspace}/threads/{thread}": {"get", "patch"},
        "/v1/workspaces/{workspace}/threads:search": {"post"},
        "/v1/workspaces/{workspace}/threads/{thread}/pins": {"get"},
        "/v1/workspaces/{workspace}/threads/{thread}/files": {"get"},
        "/v1/workspaces/{workspace}/commands": {"get"},
        "/v1/workspaces/{workspace}/commands/{command}:run": {"post"},
        "/v1/workspaces/{workspace}/posts:search": {"post"},
        "/v1/workspaces/{workspace}/posts/{post}/reactions": {"post"},
        "/v1/workspaces/{workspace}/posts/{post}/reactions/{emoji}": {"delete"},
        "/v1/workspaces/{workspace}/decisions/{decision}:answer": {"post"},
        "/v1/workspaces/{workspace}/decisions/{decision}:settle": {"post"},
        "/v1/workspaces/{workspace}/posts/{post}/actions/{action}:tap": {"post"},
    }.items():
        assert set(d["paths"][path]) == methods, path
    assert set(d["components"]["schemas"]["Thread"]["properties"]) >= {"unread", "readThrough", "lastPost", "item"}


def test_linked_names_only_what_the_reader_may_see(env):  # noqa: F811
    """Linked's summaries come from the ids a response holds; a stray one never brings in a name the reader couldn't
    see on /v1: a member outside the workspace who wrote nothing here, a file that's someone else's unposted upload."""
    from types import SimpleNamespace

    from messageboard.server import db
    from messageboard.server.v1.common import Workspace
    from messageboard.typed.convert import linked
    from pointman.v1 import conversations_pb2, ids_pb2

    c, james, scene = env["client"], env["james"], env["scene"]
    tid = new_thread(c, james, "Linked", "Root")["id"]["value"]
    wrote = new_post(c, scene, tid, "Before I left")
    up = upload(c, james, png())
    unposted = ok(c.post("/v1/workspaces/ws_1/files", headers=james, json={
        "name": "draft.png", "renditions": [{"sha256": up["sha256"], "name": "draft.png"}]}), 201)["id"]
    conn = db.connect(env["data"] / "board.db")
    try:
        stranger = db.ensure_member(conn, "stranger", "Stranger", "human", None)
        conn.execute("DELETE FROM workspace_members WHERE member_id IN (?, (SELECT id FROM members WHERE handle = 'scene'))",
                     (stranger,))   # neither is the workspace's now; scene wrote here, the stranger never did
        people = {r["handle"]: r["id"] for r in conn.execute("SELECT id, handle FROM members")}
        holding = conversations_pb2.Reaction(emoji="👀", by=[ids_pb2.MemberId(value=f"mem_{people[h]}")
                                                             for h in ("james", "scene", "stranger")])
        files = conversations_pb2.ThreadFile(file=ids_pb2.FileId(value=unposted))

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
    assert wrote["author"]["value"] == f"mem_{people['scene']}"
