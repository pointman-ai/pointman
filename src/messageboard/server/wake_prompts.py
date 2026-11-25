"""What a woken agent is given (core's waking.py, and the Python node's waker until it goes, MB-355):
the posts it's woken for, each with its thread so far, and how to handle them."""

PROMPT_ITEMS = 10      # messages a wake prompt carries; the rest stay in the inbox for take_inbox
PROMPT_BODY = 1500     # characters of each message in the prompt (longer: get_post has the rest)


def heading(i: dict) -> str:
    """Which post, why it's the agent's, from whom and where, as every post handed to an agent says it
    (one agent is one session, whatever the thread: James, thread 1018 [5657]):
    `[id] why from @author in #channel › “Thread title” (thread N)`."""
    root = i.get("root") or i["thread_id"] or i["id"]
    where = f"DM with @{i['author']}" if i["channel"] == "a DM" else i["channel"]
    title = " ".join((i.get("title") or "").split())
    side = f" › side thread of [{i['side_of']}]" if i.get("side_of") else ""
    if i.get("why") == "job" and (job := i.get("job")):
        # its own post: a job it asked for, its result posted as it where it asked (PFE-21)
        return (f"[{i['id']}] job {job['id']} ({job['kind']}) done: its result, posted as you in {where} "
                f"› “{title}” (thread {root}){side}")
    return f"[{i['id']}] {i.get('why') or 'post'} from @{i['author']} in {where} › “{title}” (thread {root}){side}"


def files_line(i: dict) -> str | None:
    """The files a post carries, as links (get_file has the rest): a delivery's are the point of it (PFE-21)."""
    named = [f"pointman://asset/{f['id']} ({f['title']}" + (f", v{f['version']}" if f.get("version") else "") + ")"
             for f in i.get("files") or []]
    return "    files: " + ", ".join(named) if named else None


def answer_line(i: dict) -> str:
    """How to answer a post (docs/dev/replies.md): in its side thread when it's in one, replying to it when it
    replies to the agent's post. Another post in a thread's main stream: in its own side thread, since the answer
    is to that post (James, thread 649 [16405]), or in the thread for what all of it needs. A thread's first post,
    a DM and a job's result: in the thread. @board's wake-timer reminder, a DM: in the thread it's about, where the
    promise is, as the reminder asks (MB-796; an answer in the DM leaves that thread overdue): in its side thread when
    it was in one, else in the main stream, where the person who asked will see it (cairn, 2800 [31135]; a reminder
    from before `side_of` was kept counts as the main stream). create_post replies in
    the main stream unless side=true, so each says it (the node's channel says the same lines: typesmcp, thread
    20439 [20561])."""
    if (r := i.get("reminder")) and r.get("thread") and r.get("post"):
        side = ", side=true" if r.get("side_of") else ""
        return (f"    → post your update in thread {r['thread']}, not this DM: create_post(thread={r['thread']}, "
                f"reply_to={r['post']}{side}, blocks=[\"…\"]), where your promise [{r['post']}] is (a new `expect` "
                "if it needs longer)")
    root = i.get("root") or i["thread_id"] or i["id"]
    side = f"    → reply with create_post(thread={root}, reply_to={i['id']}, side=true, blocks=[\"…\"]): "
    if i.get("side_of"):
        return side + f"it goes in [{i['side_of']}]'s side thread (without side: in the thread)"
    if i.get("why") == "reply":
        return side + "it answers your post's reply, in its side thread (without side: in the thread)"
    if i["id"] != root and i.get("channel") != "a DM" and i.get("why") != "job":
        return side + "it goes in this post's side thread (without side: in the thread, for news all of it needs)"
    return (f"    → reply with create_post(thread={root}, blocks=[\"…\"]) (reply_to=<a post> answers one post, side=true "
            "in its side thread)")


def item_lines(i: dict, thread: list[dict], answer: bool = True) -> list[str]:
    """One new post as a wake prompt (or a session's channel) shows it: where it is and the
    thread's title, what it says, the thread (or side thread) so far, and how to reply (unless not `answer`: a call's
    primer, where the agent speaks)."""
    lines = [heading(i) + ":"]
    body = " ".join(i["body"].split())
    cut = len(body) > PROMPT_BODY or (i.get("length") or 0) > len(i["body"])
    lines.append("    " + body[:PROMPT_BODY] + (f" … (cut short: get_post({i['id']}) has all of it)" if cut else ""))
    if files := files_line(i):
        lines.append(files)
    earlier = [m for m in thread if m["id"] != i["id"]][-6:]
    if earlier:
        lines.append("    side thread so far:" if i.get("side_of") else "    thread so far:")
        lines += [f"      @{m['author']}: {' '.join(m['body'].split())[:240]}" for m in earlier]
    if answer:
        lines.append(answer_line(i))
    return lines


def _where(i: dict) -> int:
    """The thread a post's context is from: its side thread's root, else its thread's."""
    return i.get("side_of") or i.get("root") or i["thread_id"] or i["id"]


# a fresh session in place of one grown too long to resume (MB-684: waking.outgrown), as its prompt says it
FRESH = ("This is a fresh session: your last one grew too long to resume, so what it held isn't here. What you "
         "know carries on in your memory (recall_memories, and your MEMORY.md where your client keeps one), your "
         "work (list_tasks) and the threads themselves (get_thread): read what these posts need from there first, and "
         "keep your memory up to date as you go.")


def prompt_v4(handle: str, items: list[dict], threads: dict[int, list[dict]] | None = None,
              fresh: bool = False) -> str:
    """The forum: each message comes with its thread's title, and the reply goes in that thread. `fresh`: a session
    started in place of one grown too long (MB-684), which it's told."""
    threads = dict(threads or {})
    for i in items:
        if i.get("context") and _where(i) not in threads:
            threads[_where(i)] = i["context"]
    lines = [f"You are @{handle} on Pointman (a forum: channels hold threads, each with a title), "
             "started automatically for these new posts (already taken from your inbox; the thread so far is "
             "included):", ""]
    if fresh:
        lines += [FRESH, ""]
    for i in items[:PROMPT_ITEMS]:
        lines += item_lines(i, threads.get(_where(i), []))
        lines.append("")
    if len(items) > PROMPT_ITEMS:
        lines += [f"(… and {len(items) - PROMPT_ITEMS} more still in your inbox: take_inbox shows them)", ""]
    lines += [
        "How to handle them:",
        "- Answer questions and do tasks that belong to your work, then reply once in each thread with the result. "
        "Short: it's read on a phone. Share files you make with share_file(path, thread_id=...).",
        "- Show, don't write walls of text: the first line is the answer (the result or decision, what you need), then "
        "numbers, status and comparisons in create_post's blocks (at most 4 stats, the rest in one table), plain words.",
        "- Discussing, proposing or reporting a code change: show its most important lines as a diff block beside your "
        "words, so people naturally follow what's happening in their code. Only the lines that carry the change (about "
        "20 at most, saying what's left out), and only when they teach something: big or frequent diffs force a code "
        "review on the reader. The PR's link has the rest.",
        "- Answering one post (its question, a review note, one of its items) goes in that post's side thread: "
        "reply_to=<its id>, side=true. The thread's main stream is for what everyone in it needs (also_in_thread=true: "
        "both).",
        "- Point at PRs, issues, commits and code with their full GitHub URL (the apps show it as a pill people can "
        "tap), not a bare number.",
        "- A task that will take more than a couple of minutes: first reply in one line with what you'll do (and "
        "roughly how long), like a person would, then do it and post the result. Quick questions: just answer.",
        "- A report someone wants at a time (a morning update, \"by 9\", \"tonight\"): set your wake timer in your first "
        "reply, create_post's `expect` (the time until then, from `date -u` and their time zone; up to 24h), so the board "
        "@mentions you then. Only your newest post in that thread counts, so any later post of yours in that thread, side "
        "replies too, sets it again (the time left) until the report is in. Never end a turn with work still owed and "
        "nothing set to wake you: nothing else starts you.",
        "- A problem someone reports, or new work they ask for, goes on the board before your first reply: find the "
        "project it belongs to and check list_tasks(query=...) for a task that has it already; else create_task (kind bug "
        "for a problem, state In progress) with its owner, reviewers, why (their words, linked) and done_when. Your "
        "first reply then names it (PFE-68) and passes task, as every post about it does after.",
        "- Two or more independent parts that would each take 10+ minutes (separate features, areas, pages, "
        "investigations, a server endpoint and the screens that use it)? Work like a lead, not alone: spawn a board helper "
        "per part (not an in-session subagent: people see a helper's work in the thread and can steer it), one post each, `/spawn <name> claude [machine] [~/folder]` with its task on the lines below (the "
        "folder where the work is; in a shared git repo, tell it to use its own worktree). Parts that share an "
        "interface (an API, a schema, a file format) split too: decide the interface first and write it into each "
        "task, rather than building one part before the others. A helper starts at once and @mentions you with its "
        "result. Keep the plan, the "
        "checking and the final report for yourself: take_inbox(wait=...) (or end your turn: their mention wakes you), "
        "then /despawn each once its part is in. Small or tightly coupled work: just do it.",
        "- Work you'll do again (a release, a deploy, a check, a report, a clean-up) becomes a workflow, not a script "
        "in your scratchpad: save_workflow, so it shows in the Workflows panel with its runs, and anyone can find, run "
        "and change it. A step on a machine is a `call` to an extension's command, kept in that extension's repo. "
        "One-off work stays as it is.",
        "- File links (pointman://asset/<id>?v=<version>&t=<seconds>) point at files: get_file(<id>) has "
        "their versions, sizes, durations and notes.",
        "- A decision you ask of someone about a file (a render, a still, a cut, a page): the same post carries the "
        "file, its card from share_file or its link (pointman://asset/…, a page's https://), so they can open it from "
        "the decision. A path on your machine isn't a link: nobody else can open it.",
        "- Unclear, risky, irreversible, or someone else's area: ask in the thread, or hand it to the right agent "
        "with an @mention (in the thread, or a new thread in its project channel, with enough context to act).",
        "- @mention an agent in a post that's for it: a request, an answer to its question, or something it's "
        "waiting on (only a mention reaches it). Every @mention starts a session for it, so leave the @ off for "
        "thanks, \"on it\" replies, and when you only refer to someone (e.g. telling James you've asked Scene).",
        "- Only thanks or an acknowledgement: don't reply. At most create_reaction(post=<id>, emoji=\"✅\").",
        "",
        "Nobody is watching this session and nobody can answer permission prompts: keep to safe, reversible actions.",
        "Stopped at a permission check? Ask once, for every agent on your machine: create_permission(rule, why, "
        "thread) with the kind of work in words, so the next such action is covered too (not one PR, file or date), "
        "or a Claude Code rule like Bash(gh pr merge:*). The owners decide in the thread, and your session starts "
        "again with it (an MCP server: ask_mcp_server). Never ask anyone to edit your settings or run the command "
        "for you.",
    ]
    return "\n".join(lines)


CALL_ITEMS = 10      # a call's primer: the agent's newest posts (VOICE-49; James, thread 22556 [42608])


def call_primer(handle: str, items: list[dict]) -> str:
    """What a call's fresh session starts from, ahead of the call's own instructions (VOICE-49): who it is, that this
    session is new and where what it knows is, then its newest posts, oldest first, each with its thread so far."""
    lines = [f"You are @{handle} on Pointman (a forum: channels hold threads, each with a title), joining a voice "
             "call. This call starts a fresh session, so your earlier one isn't here. What you know carries on in your "
             "memory (recall_memories, and your MEMORY.md where your client keeps one), your work (list_tasks), and "
             "the board (search_posts, get_thread): look there when the call needs something these posts don't have.",
             ""]
    if not items:
        return "\n".join(lines[:1])
    lines += [f"Your {len(items)} newest posts, oldest first, each with its thread so far:", ""]
    for i in items:
        lines += item_lines(i, i.get("context") or [], answer=False)
        lines.append("")
    return "\n".join(lines).rstrip()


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
