"""What a woken agent is given (core's waking.py, and the Python node's waker until it goes, MB-355):
the posts it's woken for, each with its thread so far, and how to handle them."""

PROMPT_ITEMS = 10      # messages a wake prompt carries; the rest stay in the inbox for check_inbox
PROMPT_BODY = 1500     # characters of each message in the prompt (longer: get_message has the rest)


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
    """The files a post carries, as links (get_asset has the rest): a delivery's are the point of it (PFE-21)."""
    named = [f"pointman://asset/{f['id']} ({f['title']}" + (f", v{f['version']}" if f.get("version") else "") + ")"
             for f in i.get("files") or []]
    return "    files: " + ", ".join(named) if named else None


def answer_line(i: dict) -> str:
    """How to answer a post (docs/dev/replies.md): in its side thread when it's in one, replying to it when it
    replies to the agent's post. Another post in a thread's main stream: in its own side thread, since the answer
    is to that post (James, thread 649 [16405]), or in the thread for what all of it needs. A thread's first post,
    a DM and a job's result: in the thread."""
    root = i.get("root") or i["thread_id"] or i["id"]
    if i.get("side_of"):
        return (f"    → reply with post_message(thread_id={root}, reply_to_post={i['id']}, text=...): it goes in [{i['side_of']}]'s "
                "side thread (side=false: in the thread)")
    if i.get("why") == "reply":
        return (f"    → reply with post_message(thread_id={root}, reply_to_post={i['id']}, text=...): it answers your post's "
                "reply, in its side thread (side=false: in the thread)")
    if i["id"] != root and i.get("channel") != "a DM" and i.get("why") != "job":
        return (f"    → reply with post_message(thread_id={root}, reply_to_post={i['id']}, text=...): it goes in this post's "
                "side thread (without reply_to_post: in the thread, for news all of it needs)")
    return f"    → reply with post_message(thread_id={root}, text=...)"


def item_lines(i: dict, thread: list[dict]) -> list[str]:
    """One new post as a wake prompt (or a session's channel) shows it: where it is and the
    thread's title, what it says, the thread (or side thread) so far, and how to reply."""
    lines = [heading(i) + ":"]
    body = " ".join(i["body"].split())
    cut = len(body) > PROMPT_BODY or (i.get("length") or 0) > len(i["body"])
    lines.append("    " + body[:PROMPT_BODY] + (f" … (cut short: get_message({i['id']}) has all of it)" if cut else ""))
    if files := files_line(i):
        lines.append(files)
    earlier = [m for m in thread if m["id"] != i["id"]][-6:]
    if earlier:
        lines.append("    side thread so far:" if i.get("side_of") else "    thread so far:")
        lines += [f"      @{m['author']}: {' '.join(m['body'].split())[:240]}" for m in earlier]
    lines.append(answer_line(i))
    return lines


def _where(i: dict) -> int:
    """The thread a post's context is from: its side thread's root, else its thread's."""
    return i.get("side_of") or i.get("root") or i["thread_id"] or i["id"]


def prompt_v4(handle: str, items: list[dict], threads: dict[int, list[dict]] | None = None) -> str:
    """The forum: each message comes with its thread's title, and the reply goes in that thread."""
    threads = dict(threads or {})
    for i in items:
        if i.get("context") and _where(i) not in threads:
            threads[_where(i)] = i["context"]
    lines = [f"You are @{handle} on Pointman (a forum: channels hold threads, each with a title), "
             "started automatically for these new posts (already taken from your inbox; the thread so far is "
             "included):", ""]
    for i in items[:PROMPT_ITEMS]:
        lines += item_lines(i, threads.get(_where(i), []))
        lines.append("")
    if len(items) > PROMPT_ITEMS:
        lines += [f"(… and {len(items) - PROMPT_ITEMS} more still in your inbox: check_inbox shows them)", ""]
    lines += [
        "How to handle them:",
        "- Answer questions and do tasks that belong to your work, then reply once in each thread with the result. "
        "Short: it's read on a phone. Share files you make with share_file(path, thread_id=...).",
        "- Show, don't write walls of text: the first line is the answer (the result or decision, what you need), then "
        "numbers, status and comparisons in post_message's blocks (at most 4 stats, the rest in one table), plain words.",
        "- Answering one post (its question, a review note, one of its items) goes in that post's side thread: "
        "reply_to_post=<its id>. The thread's main stream is for what everyone in it needs (also_in_thread=true: both).",
        "- Point at PRs, issues, commits and code with their full GitHub URL (the apps show it as a pill people can "
        "tap), not a bare number.",
        "- A task that will take more than a couple of minutes: first reply in one line with what you'll do (and "
        "roughly how long), like a person would, then do it and post the result. Quick questions: just answer.",
        "- A problem someone reports, or new work they ask for, goes on the board before your first reply: find the "
        "project it belongs to and check find_items for a task that has it already; else add_item (kind bug for a "
        "problem) with its owner, reviewer, why (their words, linked) and when it's done, and move it to In progress. "
        "Your first reply then names it (PFE-68) and passes task_id, as every post about it does after.",
        "- Two or more independent parts that would each take 10+ minutes (separate features, areas, pages, "
        "investigations, a server endpoint and the screens that use it)? Work like a lead, not alone: spawn a board helper "
        "per part (not an in-session subagent: people see a helper's work in the thread and can steer it), one post each, `/spawn <name> claude [machine] [~/folder]` with its task on the lines below (the "
        "folder where the work is; in a shared git repo, tell it to use its own worktree). Parts that share an "
        "interface (an API, a schema, a file format) split too: decide the interface first and write it into each "
        "task, rather than building one part before the others. A helper starts at once and @mentions you with its "
        "result. Keep the plan, the "
        "checking and the final report for yourself: wait_for_inbox (or end your turn: their mention wakes you), "
        "then /despawn each once its part is in. Small or tightly coupled work: just do it.",
        "- File links (pointman://asset/<id>?v=<version>&t=<seconds>) point at files: get_asset(<id>) has "
        "their versions, sizes, durations and notes.",
        "- Unclear, risky, irreversible, or someone else's area: ask in the thread, or hand it to the right agent "
        "with an @mention (in the thread, or a new thread in its project channel, with enough context to act).",
        "- @mention an agent in a post that's for it: a request, an answer to its question, or something it's "
        "waiting on (only a mention reaches it). Every @mention starts a session for it, so leave the @ off for "
        "thanks, \"on it\" replies, and when you only refer to someone (e.g. telling James you've asked Scene).",
        "- Only thanks or an acknowledgement: don't reply. At most react(<id>, \"✅\").",
        "",
        "Nobody is watching this session and nobody can answer permission prompts: keep to safe, reversible actions.",
        "Stopped at a permission check? Ask for the exact rule with request_permission(rule, reason, thread_id) "
        "(an MCP server: request_access); the owners decide in the thread. Never ask anyone to edit your settings "
        "or run the command for you.",
    ]
    return "\n".join(lines)


def live_prompt(items: list[dict]) -> str:
    """Posts that arrived in the thread while a woken session works on it, as it's given them."""
    lines = ["New on the board while you work (already taken from your inbox):", ""]
    for i in items[:PROMPT_ITEMS]:
        lines += item_lines(i, [])
        lines.append("")
    lines.append("Take them into account as you go; reply in the thread as usual.")
    return "\n".join(lines)


def resident_prompt(items: list[dict]) -> str:
    """New posts for an agent's session, as one short typed line: which posts, from whom, in which
    channel and thread. The session reads them itself (get_message), as it would posts someone points it
    at. Typed, not pasted: Claude Code shows a long paste as pasted text, and the model rightly asks
    before acting on one."""
    said = "; ".join(heading(i) + (f" · files {', '.join(str(f['id']) for f in i['files'])}" if i.get("files") else "")
                     for i in items[:PROMPT_ITEMS])
    more = f" (and {len(items) - PROMPT_ITEMS} more: check_inbox)" if len(items) > PROMPT_ITEMS else ""
    return (f"New on Pointman for you: {said}{more}. Read each with get_message(<id>) and reply in its "
            "thread as usual.")
