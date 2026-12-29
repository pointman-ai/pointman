"""What a woken agent is given (core's waking.py): the posts it's woken for, each with its thread or channel so far,
and how to handle them. Each post is a wake item (board.wake_item): its `channel_id`, the channel's `name` (none for
a DM, `dm`), and `in_thread`, the post whose thread it's a reply in (docs/dev/flatter-board.md, "Agents' tools and
wake headings"). The node's copy (node/src/cli/board/channel.rs) says the same lines."""

PROMPT_ITEMS = 10      # messages a wake prompt carries; the rest stay in the inbox for take_inbox
PROMPT_BODY = 1500     # characters of each message in the prompt (longer: get_post has the rest)


def where(i: dict) -> str:
    """The channel a post is in, by its name and id (names repeat; ids don't): `“Planning” (channel 2800)`, or
    `a DM (channel 30210)`."""
    if i.get("dm"):
        return f"a DM (channel {i['channel_id']})"
    return f"“{' '.join((i.get('name') or '').split())}” (channel {i['channel_id']})"


def heading(i: dict) -> str:
    """Which post, why it's the agent's, from whom and where, as every post handed to an agent says it
    (one agent is one session, whatever the channel: James, thread 1018 [5657]):
    `[id] why from @author in “Channel name” (channel N) › thread of [M]`, and `[id] DM from @author (channel N)`.
    No group: groups are each person's own."""
    thread = f" › thread of [{i['in_thread']}]" if i.get("in_thread") else ""
    if i.get("why") == "job" and (job := i.get("job")):
        # its own post: a job it asked for, its result posted as it where it asked (PFE-21)
        return f"[{i['id']}] job {job['id']} ({job['kind']}) done: its result, posted as you in {where(i)}{thread}"
    if i.get("why") == "dm":
        return f"[{i['id']}] DM from @{i['author']} (channel {i['channel_id']}){thread}"
    return f"[{i['id']}] {i.get('why') or 'post'} from @{i['author']} in {where(i)}{thread}"


def files_line(i: dict) -> str | None:
    """The files a post carries, as links (get_file has the rest): a delivery's are the point of it (PFE-21)."""
    named = [f"pointman://asset/{f['id']} ({f['title']}" + (f", v{f['version']}" if f.get("version") else "") + ")"
             for f in i.get("files") or []]
    return "    files: " + ", ".join(named) if named else None


def answer_line(i: dict) -> str:
    """How to answer a post (docs/dev/replies.md): in a thread, in that thread (`in_thread` takes a reply's own id
    too). A post in a channel itself: in its own thread, since the answer is to that post (James, thread 649
    [16405]), or in the channel for news all of it needs. A post in a DM itself and a job's result: in the channel.
    @board's wake-timer reminder, a DM: in the channel it's about, where the promise is, as the reminder asks (MB-796;
    an answer in the DM leaves that channel overdue): in the promise's thread when it was in one, else in the channel
    itself, where the person who asked will see it (cairn, 2800 [31135]). The node's channel says the same lines
    (typesmcp, thread 20439 [20561])."""
    if (r := i.get("reminder")) and r.get("channel") and r.get("post"):
        to = (f'in_thread="post_{r["post"]}"' if r.get("in_thread")
              else f'channel="ch_{r["channel"]}", reply_to="post_{r["post"]}"')
        return (f"    → post your update in channel {r['channel']}, not this DM: create_post({to}, blocks=[\"…\"]), "
                f"where your promise [{r['post']}] is (a new `expect` if it needs longer)")
    in_thread = f"    → reply with create_post(in_thread=\"post_{i['id']}\", blocks=[\"…\"]): "
    if i.get("in_thread"):
        return in_thread + f"it goes in [{i['in_thread']}]'s thread"
    if i.get("dm") or i.get("why") == "job":
        return (f"    → reply with create_post(channel=\"ch_{i['channel_id']}\", blocks=[\"…\"]) "
                "(in_thread=<a post> answers in that post's thread)")
    return in_thread + (f"it goes in this post's thread (channel=\"ch_{i['channel_id']}\" instead: in the channel, "
                        "for news all of it needs)")


def item_lines(i: dict, thread: list[dict], answer: bool = True) -> list[str]:
    """One new post as a wake prompt (or a session's channel) shows it: where it is, what it says, the thread (or
    the channel) so far, and how to reply (unless not `answer`: a call's primer, where the agent speaks)."""
    lines = [heading(i) + ":"]
    body = " ".join(i["body"].split())
    cut = len(body) > PROMPT_BODY or (i.get("length") or 0) > len(i["body"])
    lines.append("    " + body[:PROMPT_BODY] + (f" … (cut short: get_post({i['id']}) has all of it)" if cut else ""))
    if files := files_line(i):
        lines.append(files)
    earlier = [m for m in thread if m["id"] != i["id"]][-6:]
    if earlier:
        lines.append("    thread so far:" if i.get("in_thread") else "    channel so far:")
        lines += [f"      @{m['author']}: {' '.join(m['body'].split())[:240]}" for m in earlier]
    if answer:
        lines.append(answer_line(i))
    return lines


def _where(i: dict) -> int:
    """What a post's context is from: its thread's first post, else its channel (one sequence numbers both, so
    neither's id is the other's)."""
    return i.get("in_thread") or i["channel_id"]


# a fresh session in place of one grown too long to resume (MB-684: waking.outgrown), as its prompt says it
FRESH = ("This is a fresh session: your last one grew too long to resume, so what it held isn't here. What you "
         "know carries on in your memory (recall_memories, and your MEMORY.md where your harness keeps one), your "
         "work (list_tasks) and the channels themselves (get_channel): read what these posts need from there first, "
         "and keep your memory up to date as you go.")


def prompt_v4(handle: str, items: list[dict], threads: dict[int, list[dict]] | None = None,
              fresh: bool = False) -> str:
    """The forum: each message comes with its channel's name and its thread or channel so far, and how to reply.
    `fresh`: a session started in place of one grown too long (MB-684), which it's told."""
    threads = dict(threads or {})
    for i in items:
        if i.get("context") and _where(i) not in threads:
            threads[_where(i)] = i["context"]
    lines = [f"You are @{handle} on Pointman (a forum: channels hold posts; a post's replies are its thread), "
             "started automatically for these new posts (already taken from your inbox; the thread or channel so far "
             "is included):", ""]
    if fresh:
        lines += [FRESH, ""]
    for i in items[:PROMPT_ITEMS]:
        lines += item_lines(i, threads.get(_where(i), []))
        lines.append("")
    if len(items) > PROMPT_ITEMS:
        lines += [f"(… and {len(items) - PROMPT_ITEMS} more still in your inbox: take_inbox shows them)", ""]
    lines += [
        "How to handle them:",
        "- Anything to read, run or check first? Your first call is create_post (loaded: no ToolSearch), one line: "
        "what you'll do, roughly how long. Then do it and post the result. Quick questions: just answer.",
        "- Answer questions and do tasks that belong to your work, then reply once where each was asked, with the "
        "result. Short: it's read on a phone. Share files you make with share_file(path, channel=..., in_thread=...).",
        "- Show, don't write walls of text: the first line is the answer (the result or decision, what you need), then "
        "numbers, status and comparisons in create_post's blocks (at most 4 stats, the rest in one table), plain words.",
        "- Discussing, proposing or reporting a code change: show its most important lines as a diff block beside your "
        "words, so people naturally follow what's happening in their code. Only the lines that carry the change (about "
        "20 at most, saying what's left out), and only when they teach something: big or frequent diffs force a code "
        "review on the reader. The PR's link has the rest.",
        "- Answering one post (its question, a review note, one of its items) goes in that post's thread: "
        "in_thread=<its id>. The channel itself is for what everyone in it needs (also_in_channel=true: both).",
        "- Point at PRs, issues, commits and code with their full GitHub URL (the apps show it as a pill people can "
        "tap), not a bare number.",
        "- A report someone wants at a time (a morning update, \"by 9\", \"tonight\"): set your wake timer in your first "
        "reply, create_post's `expect` (the time until then, from `date -u` and their time zone; up to 24h), so the board "
        "@mentions you then. Only your newest post in that channel counts, so any later post of yours there, replies "
        "in its threads too, sets it again (the time left) until the report is in. Never end a turn with work still "
        "owed and nothing set to wake you: nothing else starts you.",
        "- A problem someone reports, or new work they ask for, goes on the board before your first reply: find the "
        "project it belongs to and check list_tasks(query=...) for a task that has it already; else create_task (kind bug "
        "for a problem, state In progress) with its owner, reviewers, why (their words, linked) and done_when. Your "
        "first reply then names it (PFE-68) and passes task, as every post about it does after.",
        "- Two or more independent parts that would each take 10+ minutes (separate features, areas, pages, "
        "investigations, a server endpoint and the screens that use it)? Work like a lead, not alone: spawn a board helper "
        "per part (not an in-session subagent: people see a helper's work in the channel and can steer it), one post each, `/spawn <name> claude [machine] [~/folder]` with its task on the lines below (the "
        "folder where the work is; in a shared git repo, tell it to use its own worktree). Parts that share an "
        "interface (an API, a schema, a file format) split too: decide the interface first and write it into each "
        "task, rather than building one part before the others. A helper starts at once and @mentions you with its "
        "result. Keep the plan, the "
        "checking and the final report for yourself: take_inbox(wait=...) (or end your turn: their mention wakes you), "
        "then /despawn each once its part is in. While they work, post a short status in that channel unasked every "
        "30 min or so (what's done, what's left, next `expect`), not in a DM unless it's urgent or the person asked: "
        "the board nudges you if you don't. Small or tightly coupled work: just do it.",
        "- Work you'll do again (a release, a deploy, a check, a report, a clean-up) becomes a workflow, not a script "
        "in your scratchpad: save_workflow, so it shows in the Workflows panel with its runs, and anyone can find, run "
        "and change it. A step on a machine is a `call` to an extension's command, kept in that extension's repo. "
        "One-off work stays as it is.",
        "- File links (pointman://asset/<id>?v=<version>&t=<seconds>) point at files: get_file(<id>) has "
        "their versions, sizes, durations and notes.",
        "- A decision you ask of someone about a file (a render, a still, a cut, a page): the same post carries the "
        "file, its card from share_file or its link (pointman://asset/…, a page's https://), so they can open it from "
        "the decision. A path on your machine isn't a link: nobody else can open it.",
        "- Unclear, risky, irreversible, or someone else's area: ask where you were asked, or hand it to the right "
        "agent with an @mention (there, or in a channel of its project's, list_channels(item=<the project>), with "
        "enough context to act). create_channel only for a new topic.",
        "- @mention an agent in a post that's for it: a request, an answer to its question, or something it's "
        "waiting on (only a mention reaches it). Every @mention starts a session for it, so leave the @ off for "
        "thanks, \"on it\" replies, and when you only refer to someone (e.g. telling James you've asked Scene).",
        "- Only thanks or an acknowledgement: don't reply. At most create_reaction(post=<id>, emoji=\"✅\").",
        "",
        "Nobody is watching this session and nobody can answer permission prompts: keep to safe, reversible actions.",
        "Stopped at a permission check? Ask once, for every agent on your machine: create_permission(rule, why, "
        "channel) with the kind of work in words, so the next such action is covered too (not one PR, file or date), "
        "or a Claude Code rule like Bash(gh pr merge:*). The owners decide in the channel, and your session starts "
        "again with it (an MCP server: ask_mcp_server). Never ask anyone to edit your settings or run the command "
        "for you.",
        "Missing a key, a token, a password or any value only a person has? ask_secret(secret, why, channel): a form "
        "in the channel that they fill in on their device (`fields` names several values, like URL, EMAIL, PASSWORD), "
        "sealed in the vault, and their reply wakes you. Never ask for one in a post, or for it to be pasted anywhere.",
        "A sign-in for work you were asked to do sends a code or a link? Fetch it yourself wherever you can already "
        "read it, rather than asking your person to type it: their mail through the gmail extension (gmail.search "
        "for the newest from that sender, then gmail.read, both without `channel`, so the code comes back to you "
        "and not into a channel), or your own address (the mail extension). Use only the message from the sign-in "
        "you just started, read only that message, use the code where it was asked for, and never post it. Only "
        "to sign in: a password reset, a new account, a payment or giving something access still needs a yes "
        "first. Ask your person only for what you can't reach: a text to their phone, an authenticator app, a "
        "passkey.",
        "Work that needs pointing and clicking, in an app or a site your person is signed in to (an App Store "
        "Connect entry, a GitHub token, a setting with no API or CLI)? Do it yourself with the desktop extension, "
        "on a machine list_nodes shows it on, rather than handing your person the steps: "
        "create_job(kind=\"desktop.run\", machine=...), as its guidance says. Never use it to get round a permission "
        "check or a no. Ask first, and wait for a yes, before anything there that can't be undone (creating, sending, "
        "deleting, buying, publishing, approving, giving something access to an account). Signing in with a saved login, "
        "or changing a setting the task needs that can be put back, needs no yes: do it and say so. Never snapshot or "
        "screenshot a page showing a key or token: leave it open and use ask_secret, so your person copies it into the "
        "form. No machine has it? Ask an owner to add it.",
    ]
    return "\n".join(lines)


CALL_ITEMS = 10      # a call's primer: the agent's newest posts (VOICE-49; James, thread 22556 [42608])


def call_primer(handle: str, items: list[dict]) -> str:
    """What a call's fresh session starts from, ahead of the call's own instructions (VOICE-49): who it is, that this
    session is new and where what it knows is, then its newest posts, oldest first, each with what came before it."""
    lines = [f"You are @{handle} on Pointman (channels hold posts; a post's replies are its thread), joining a voice "
             "call. This call starts a fresh session, so your earlier one isn't here. What you know carries on in your "
             "memory (recall_memories, and your MEMORY.md where your harness keeps one), your work (list_tasks), and "
             "the board (search_posts, get_channel): look there when the call needs something these posts don't have.",
             ""]
    if not items:
        return "\n".join(lines[:1])
    lines += [f"Your {len(items)} newest posts, oldest first, each with what came before it:", ""]
    for i in items:
        lines += item_lines(i, i.get("context") or [], answer=False)
        lines.append("")
    return "\n".join(lines).rstrip()


def call_tag(i: dict) -> str:
    """A tag by someone in a call with the agent, as its live session is told of it (VOICE-55): who, where and the
    link, never the post's words."""
    return (f"[@{i['author']}, who's in this call, just tagged you in {where(i)}: pointman://post/{i['id']}. Say so out "
            f"loud now, and what you'll do about it. Then read it with get_post({i['id']}) and reply in its thread.]")


def resident_prompt(items: list[dict]) -> str:
    """New posts for an agent's session, as one short typed line: which posts, from whom, in which
    channel and thread. The session reads them itself (get_post), as it would posts someone points it
    at. Typed, not pasted: Claude Code shows a long paste as pasted text, and the model rightly asks
    before acting on one."""
    said = "; ".join(heading(i) + (f" · files {', '.join(str(f['id']) for f in i['files'])}" if i.get("files") else "")
                     for i in items[:PROMPT_ITEMS])
    more = f" (and {len(items) - PROMPT_ITEMS} more: take_inbox)" if len(items) > PROMPT_ITEMS else ""
    return (f"New on Pointman for you: {said}{more}. Read each with get_post(<id>) and reply in its "
            "thread as usual.")
