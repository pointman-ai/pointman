"""Core waking agents for posts (waking.py): a mention, a DM or a person's reply in a thread an agent is in
becomes a run, and an `agent.wake` for the node on the agent's machine with the prompt core writes. The node
is a fake one (tests/fake_waker.py) that answers as the Rust node does; what the Rust node does with a wake
(the command line, the session, its MCP config) is tested in node/."""

import time

from messageboard.server.wake_prompts import prompt_v4
from tests.fake_waker import general, kept, post, world  # noqa: F401  (world is a fixture)
from tests.test_board import call
from tests.test_server import make_token
from tests.test_typed_events import cursor, of, since


def runs(http, headers, **params) -> list[dict]:
    return http.get("/api/runs", params=params, headers=headers).json()


def test_mention_starts_a_run_and_replies_resume_the_session(world):
    http, james, node = world["http"], world["james"], world["node"]
    ch = general(http, james)
    msg = post(http, james, ch, "@scene relight the loft please")
    cmd = node.take("agent.wake")
    p = cmd["params"]
    assert cmd["machine"] == "studio" and (p["handle"], p["channel"]) == ("scene", ch)
    assert p["session"]["how"] == "new" and p["folder"] == "~/scene-project" and "relight the loft" in p["prompt"]
    assert p["resident"] is False                          # the node runs it as `claude -p` (agent.run)
    active = runs(http, james, active="true")
    assert [(r["id"], r["handle"], r["trigger_message_id"]) for r in active] == [(p["run_id"], "scene", msg["id"])]
    # the agent acknowledges with 👀
    got = http.get(f"/api/messages/{msg['id']}", headers=james).json()
    assert got["reactions"][0]["emoji"] == "👀" and got["reactions"][0]["handles"] == ["scene"]

    node.finish(p["run_id"])
    done = runs(http, james)[0]
    assert done["status"] == "done" and done["cost_usd"] == 0.02 and done["summary"] == "Replied in the channel."
    node.quiet()                       # the same post doesn't wake it again

    # a reply in the thread resumes the same session
    post(http, james, ch, "@scene and warmer light", in_thread=msg["id"])
    again = node.take("agent.wake")["params"]
    assert again["session"] == {"id": p["session"]["id"], "how": "resume"} and "and warmer light" in again["prompt"]
    assert again["run_id"] != p["run_id"]


def test_a_failed_run_says_why_and_a_machines_post_wakes_only_whom_it_names(world):
    http, james, mac, node = world["http"], world["james"], world["mac"], world["node"]
    ch = general(http, james)
    msg = post(http, james, ch, "@scene break")
    p = node.take("agent.wake")["params"]
    node.finish(p["run_id"], "failed", error="the session ended without a result")
    run = runs(http, james)[0]
    assert (run["status"], run["error"]) == ("failed", "the session ended without a result")
    # a post from the machine itself (a script's, a job's) wakes no one, as an agent's doesn't, unless it names the
    # agent: then it wakes it, as anyone's mention does. The Python node's own notes about runs no longer exist, and
    # the Rust node posts nothing of its own (PFE-20: @linux's deliveries never woke @editor)
    post(http, mac, ch, "dailies are in", in_thread=msg["id"])
    node.quiet()
    post(http, mac, ch, "@scene dailies are in", in_thread=msg["id"])
    assert "@scene dailies are in" in node.take("agent.wake")["params"]["prompt"]


def test_runs_per_hour_cap(world):
    """Agents waking each other in a loop: past its runs an hour (core's registry), an agent woken by agents'
    posts waits. A person's post never does (James, thread 1018 [9446])."""
    from tests.fake_waker import on_node

    http, james, node = world["http"], world["james"], world["node"]
    editor = make_token(world["data"], "editor", "admin", "agent")
    on_node(world["data"], "scene", "studio", "~/scene-project", limits={"max_runs_per_hour": 3})
    ch = general(http, james)
    for i in range(4):
        post(http, editor, ch, f"@scene task {i}")
        if i < 3:
            node.finish(node.take("agent.wake")["params"]["run_id"])
    node.quiet()                       # the fourth is held back
    assert len(runs(http, james)) == 3
    post(http, james, ch, "@scene and this one")            # a person's: woken at once, with the held one
    prompt = node.take("agent.wake")["params"]["prompt"]
    assert "and this one" in prompt and "task 3" in prompt


def test_stopping_a_run_from_the_app(world):
    """Only a person stops an agent's run; it's cancelling until its node says it has stopped."""
    http, james, scene, node = world["http"], world["james"], world["scene"], world["node"]
    post(http, james, general(http, james), "@scene long job")
    rid = node.take("agent.wake")["params"]["run_id"]
    stop = f"/v1/workspaces/ws_1/runs/run_{rid}:stop"
    assert http.post(stop, headers=scene).status_code == 403
    assert http.post(stop, headers=james).json()["run"]["state"] == "STATE_CANCELLING"
    node.finish(rid, "cancelled")
    assert runs(http, james)[0]["status"] == "cancelled"


def test_thanks_in_a_thread_doesnt_start_a_session(world):
    http, james, node = world["http"], world["james"], world["node"]
    ch = general(http, james)
    msg = post(http, james, ch, "@scene relight the loft please")
    node.finish(node.take("agent.wake")["params"]["run_id"])
    post(http, james, ch, "@scene Perfect, thanks! That's all.", in_thread=msg["id"])
    node.quiet()
    # a follow-up with an actual question still wakes it
    post(http, james, ch, "@scene thanks! can you warm it up too?", in_thread=msg["id"])
    assert "warm it up too" in node.take("agent.wake")["params"]["prompt"]


def test_woken_sessions_get_the_thread_and_are_told_how_to_reply(world):
    http, james, node, data = world["http"], world["james"], world["node"], world["data"]
    ch = general(http, james)
    root = post(http, james, ch, "Loft v3 is up")
    ask = post(http, james, ch, "@scene the window light is too blue, warm it up?", in_thread=root["id"])
    prompt = node.take("agent.wake")["params"]["prompt"]
    # the prompt carries the thread so far and says exactly how to reply
    assert "Loft v3 is up" in prompt and \
        f"create_post(in_thread=\"post_{ask['id']}\", blocks=[\"…\"]): it goes in [{root['id']}]'s thread" in prompt
    assert "leave the @ off" in prompt
    # and core took the post from the agent's inbox for it
    assert kept(data, "SELECT inbox_cursor FROM members WHERE handle = 'scene'") == ask["id"]


def test_thanks_detection():
    from messageboard.server.board import is_thanks

    for text in ["thanks!", "Perfect, thanks! That's all.", "thank you so much @claude", "cheers", "great work, thx",
                 "Thanks, that's exactly what I needed"]:
        assert is_thanks(text), text
    for text in ["ok", "yes do it", "thanks, go ahead", "thanks? did it work", "thanks, now make it warmer",
                 "👍", "", "Thanks. Next: render the loft at 4K and post it in #scene when it's done please"]:
        assert not is_thanks(text), text


def test_a_mention_reaches_the_node_at_once(world):
    http, james, node = world["http"], world["james"], world["node"]
    ch = general(http, james)
    t = time.monotonic()
    msg = post(http, james, ch, "@scene quick one")
    cmd = node.take("agent.wake", timeout=5)
    assert cmd["params"]["channel"] == ch and time.monotonic() - t < 3


def test_waker_takes_only_what_the_prompt_shows(world):
    """More than 10 new posts at once: the wake's prompt carries 10 and says how many more there are; the rest
    go into that run as it starts (one agent is one session: James, thread 1018 [5655])."""
    from messageboard.server import board, db

    http, james, node, data = world["http"], world["james"], world["node"], world["data"]
    ch = general(http, james)
    conn = db.connect(data / "board.db")
    jid = kept(data, "SELECT id FROM members WHERE handle = 'james'")
    long = "@scene " + "please check this very carefully " * 80      # ~2,600 characters
    with db.transaction(conn):                                       # in at once, as core's look sees them
        ids = [board.post(conn, ch, jid, f"@scene item {n}") for n in range(12)] + [board.post(conn, ch, jid, long)]
    conn.close()
    p = node.take("agent.wake")["params"]
    assert "item 9" in p["prompt"] and "item 10" not in p["prompt"] and "3 more still in your inbox" in p["prompt"]
    rest = node.take("agent.prompt")["params"]
    assert rest["run_id"] == p["run_id"] and f"[{ids[9]}]" not in rest["text"]
    said = rest["text"]
    assert all(f"[{i}] mention from @james in “general” (channel {ch})" in said for i in ids[10:]), said
    assert kept(data, "SELECT inbox_cursor FROM members WHERE handle = 'scene'") == ids[12]
    node.quiet()


def test_long_messages_are_marked_as_cut_in_the_prompt():
    item = {"id": 7, "channel_id": 7, "name": "general", "why": "mention", "author": "james",
            "body": "x " * 3000, "length": 6000, "context": []}
    text = prompt_v4("scene", [item])
    assert "cut short: get_post(7) has all of it" in text
    short = {**item, "body": "hi", "length": 2}
    assert "cut short" not in prompt_v4("scene", [short])


def test_the_first_rule_is_to_post_before_any_other_call():
    """An agent's first post comes ~6x sooner when it's its first call (MB-1125: 5.2 s against 32.9 s at the
    median, 374 woken turns): the rule leads the list, names create_post as loaded, and the prompt is no longer."""
    item = {"id": 7, "channel_id": 7, "name": "general", "why": "mention", "author": "james",
            "body": "why is the build red?", "length": 21, "context": []}
    text = prompt_v4("scene", [item])
    first = text.split("How to handle them:\n", 1)[1].splitlines()[0]
    assert first.startswith("- Anything to read, run or check first? Your first call is create_post (loaded: no ToolSearch)")
    assert "Quick questions: just answer." in first and "couple of minutes" not in text


def test_a_reported_problem_goes_on_the_board_before_the_first_reply():
    """James, 14876 [16441]: a reported issue becomes a task first, and the "on it" reply links it (MB-538)."""
    item = {"id": 7, "channel_id": 7, "name": "general", "why": "mention", "author": "james",
            "body": "the page is grey", "length": 16, "context": []}
    text = prompt_v4("scene", [item])
    rule = next(line for line in text.splitlines() if "goes on the board before your first reply" in line)
    assert "list_tasks" in rule and "create_task" in rule and "In progress" in rule and "passes task" in rule


def test_work_an_agent_repeats_becomes_a_workflow():
    """James, 649 [23198]: agents build workflows, not hidden scripts, for tasks they repeat (MB-667)."""
    item = {"id": 7, "channel_id": 7, "name": "general", "why": "mention", "author": "james",
            "body": "deploy again", "length": 12, "context": []}
    rule = next(line for line in prompt_v4("scene", [item]).splitlines() if "becomes a workflow" in line)
    assert "save_workflow" in rule and "not a script in your scratchpad" in rule and "`call`" in rule


def test_a_code_changes_key_lines_are_shown_as_a_small_diff():
    """James, 7937 [76986]: key lines as diffs teach; big or frequent ones force a review (MB-967)."""
    from messageboard.server import mcp_tools, skill
    item = {"id": 7, "channel_id": 7, "name": "general", "why": "mention", "author": "james",
            "body": "what changes?", "length": 13, "context": []}
    rule = next(line for line in prompt_v4("scene", [item]).splitlines() if "diff block" in line)
    for text in (rule, " ".join(skill.SKILL.split())):
        assert "most important lines" in text and "about 20 at most" in text, text
        assert "big or frequent diffs force a code review" in text, text
    assert "a small diff" in mcp_tools.INSTRUCTIONS_V3


def test_a_report_wanted_at_a_time_sets_the_wake_timer_in_the_first_reply():
    """James, 25476 [28695]: a morning update can't be missed, so the agent sets its `expect` at once (MB-749)."""
    item = {"id": 7, "channel_id": 7, "name": "general", "why": "mention", "author": "james",
            "body": "update me in the morning", "length": 24, "context": []}
    rule = next(line for line in prompt_v4("scene", [item]).splitlines() if "wake timer" in line)
    assert "first reply" in rule and "`expect`" in rule
    assert "any later post of yours there, replies in its threads too, sets it again" in rule
    assert "Never end a turn with work still owed and nothing set to wake you" in rule


def test_a_fresh_session_is_told_where_what_it_knew_is():
    """MB-684: a session started in place of one grown too long says so first, and where to read up."""
    item = {"id": 7, "channel_id": 7, "name": "general", "why": "mention", "author": "james",
            "body": "carry on", "length": 8, "context": []}
    lines = prompt_v4("scene", [item], fresh=True).splitlines()
    assert lines[2].startswith("This is a fresh session") and all(
        w in lines[2] for w in ("recall_memories", "MEMORY.md", "list_tasks", "get_channel"))
    assert "fresh session" not in prompt_v4("scene", [item])


def test_another_agents_post_in_a_channel_doesnt_wake_the_agents_in_it(world):
    """A person's post in a channel an agent is in wakes it; another agent's post there doesn't (that agent
    @mentions it to ask for something). (A reply in a thread it follows wakes it, whoever writes it:
    docs/dev/flatter-board.md, "Wake rules".)"""
    http, james, node, data = world["http"], world["james"], world["node"], world["data"]
    editor = make_token(data, "editor", "member", "agent")
    ch = general(http, james)
    post(http, james, ch, "@scene relight the loft please")
    node.finish(node.take("agent.wake")["params"]["run_id"])
    # scene is in the channel now (it posted there); an update there from another agent doesn't wake it
    assert not call(http, world["scene"], "create_post", channel=f"ch_{ch}", blocks=["Relit, 4200K."])[1]
    assert not call(http, editor, "create_post", channel=f"ch_{ch}", blocks=["FYI the cut uses this shot."])[1]
    node.quiet()
    # James posting in the channel does
    post(http, james, ch, "Can you make it a bit warmer?")
    assert "a bit warmer" in node.take("agent.wake")["params"]["prompt"]


def test_the_board_hears_what_a_woken_session_is_doing(world):
    http, james, node = world["http"], world["james"], world["node"]
    ch = general(http, james)
    post(http, james, ch, "@scene relight the loft please")
    rid = node.take("agent.wake")["params"]["run_id"]
    before = cursor(http, james)
    assert runs(http, james, active="true")[0]["activity"] is None       # nothing said yet
    node.run(rid, activity="Rendering the loft", steps=1)
    run = runs(http, james, active="true")[0]
    assert (run["activity"], run["steps"]) == ("Rendering the loft", 1)
    told = [e["runUpdated"]["run"] for e in of(since(http, james, before), "runUpdated")]
    assert any(r.get("activity") == "Rendering the loft" for r in told), told     # so an open app shows it


def test_a_post_in_any_thread_goes_into_the_running_run(world):
    """One agent is one session (James, thread 1018 [5655]): while its run goes, a reply in its thread and a
    post in another thread both go into that run at once (agent.prompt), each saying its thread, so there's
    one run, not one per thread."""
    http, james, node, data = world["http"], world["james"], world["node"], world["data"]
    ch = general(http, james)
    root = post(http, james, ch, "@scene relight the loft")
    first = node.take("agent.wake")["params"]
    reply = post(http, james, ch, "@scene and warmer, please", in_thread=root["id"])
    into = node.take("agent.prompt")["params"]
    assert into["run_id"] == first["run_id"] and into["channel"] == ch
    assert f"[{reply['id']}] mention from @james in “general” (channel {ch}) › thread of [{root['id']}]" \
        in into["text"]
    # out of its inbox, so it won't start another run
    assert kept(data, "SELECT inbox_cursor FROM members WHERE handle = 'scene'") == reply["id"]
    other = post(http, james, ch, "@scene and the barn?")
    also = node.take("agent.prompt")["params"]
    assert also["run_id"] == first["run_id"] and also["channel"] == ch and \
        f"[{other['id']}] mention from @james in “general” (channel {ch})." in also["text"]
    node.quiet()
    node.finish(first["run_id"])
    node.quiet()
    # one run: both posts went into it
    assert [(r["trigger_message_id"], r["status"]) for r in runs(http, james)] == [(root["id"], "done")]


def test_a_missing_key_or_value_is_asked_for_with_ask_secrets_form():
    """James, 2800 [80923]: agents that need a value or a secret know they can use the form (MB-1001)."""
    from messageboard.server import mcp_tools
    item = {"id": 7, "channel_id": 7, "name": "general", "why": "mention", "author": "james",
            "body": "check the logs", "length": 14, "context": []}
    rule = next(line for line in prompt_v4("scene", [item]).splitlines() if "ask_secret" in line)
    assert "any value only a person has" in rule and "`fields`" in rule and "Never ask for one in a post" in rule
    assert "ask_secret's form (`fields` for several), never a post" in mcp_tools.INSTRUCTIONS_V3


def test_a_sign_ins_code_is_fetched_by_the_agent_where_it_can_read_it():
    """James, qqs [134684]: an agent with access to the mail a code went to gets it itself (MB-1229)."""
    item = {"id": 7, "channel_id": 7, "name": "general", "why": "mention", "author": "james",
            "body": "run the backfill", "length": 16, "context": []}
    rule = next(line for line in prompt_v4("scene", [item]).splitlines() if "sends a code or a link" in line)
    assert "Fetch it yourself" in rule and "gmail.search" in rule and "never post it" in rule
    assert "Ask your person only for what you can't reach" in rule
    assert "without `channel`" in rule and "the sign-in you just started" in rule
    assert "a password reset, a new account, a payment or giving something access still needs a yes" in rule
