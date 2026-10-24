"""A post's blocks as rows (TYPES-13, docs/dev/types.md). post_blocks keeps each block with its id from the table's
own sequence, so a block keeps its id through edits and moves; a layout's children (each tab's) and a custom block's
fallback are rows under it, each with its own id.

A post holds what a /v1 post may: its words (text blocks), its files (files blocks, each one the author can see,
attached as /v1 attaches them) and the display blocks /v1's post_blocks.check takes, checked by that same check. Its
body is its words, every text block's that isn't a heading, in order: what search, notifications and agents read
until the switch. A post made through /v1 has no rows. One with only words and files moves in on its first change
here; any other is changed through /v1 until the switch moves every post in (move_in, move_all).

Three families are drawn from their records when read, never stored whole (DRAWN; shipwright, 5918 [19928]): an Ask
(a decision, a question, a permission request, a secret request), a Spawn card and an ExtensionAnswer (how an
extension's command is going). Their state changes after posting, so their rows keep only their place, id and which
record they follow, and each read fills them in from it. They're core's: a change may move one, never make, change or
delete one. The one a post may bring is its decision (TYPES-7, shipwright 5918 [20293]): a new post's Ask with a
choice, checked as post_message's options are (asked), which becomes the post's decision, its row a marker."""

from __future__ import annotations

import json
from collections import Counter, defaultdict
from contextlib import nullcontext
from dataclasses import dataclass, field

from google.protobuf import json_format

from pointman.v1 import blocks_pb2, ids_pb2

from ..server import board, charts, decisions, post_blocks
from ..server import db as core_db
from ..server.v1 import conversations as v1_conv
from ..server.v1.common import ApiError, not_found
from ..server.v1.files import file_row
from . import blocks as typed_blocks, convert
from .blocks import NoHome, block_dict, block_pb
from .routes import Call

B = blocks_pb2
MAX_FILES = 12   # a /v1 post's (PostBody.files)
NOT_HERE = {"spawn": "a /spawn card is core's: post `/spawn …` as your words",
            "extension_answer": "an extension's answer is core's: run its command (RunCommand)"}


def kids(b: blocks_pb2.Block) -> list[tuple[str, object, str]]:
    """Where a block's children are: (slot, the list, its path), a tab's slot being its id."""
    family = b.WhichOneof("family")
    if family == "layout" and b.layout.WhichOneof("kind") == "stack":
        return [("", b.layout.stack.children, "layout.stack.children")]
    if family == "layout" and b.layout.WhichOneof("kind") == "tabs":
        return [(t.id, t.children, f"layout.tabs.tabs[{i}].children") for i, t in enumerate(b.layout.tabs.tabs)]
    if family == "custom":
        return [("", b.custom.fallback, "custom.fallback")]
    return []


def walk(blocks, at: str = "blocks"):
    """Every block, depth first, with where it is in the request (blocks[0].layout.stack.children[1])."""
    for i, b in enumerate(blocks):
        yield b, f"{at}[{i}]"
        for _, children, path in kids(b):
            yield from walk(children, f"{at}[{i}].{path}")


def word_blocks(blocks) -> list[tuple[blocks_pb2.Block, str]]:
    """The blocks a post's words are in, with their words: every text block that isn't a heading, in order, depth
    first (not a custom block's fallback, which says what the block does)."""
    out = []
    for b in blocks:
        if b.WhichOneof("family") == "text" and not b.text.HasField("heading") and b.text.markdown.strip():
            out.append((b, b.text.markdown.strip()))
        elif b.WhichOneof("family") == "layout":
            for _, children, _ in kids(b):
                out.extend(word_blocks(children))
    return out


def words(blocks) -> str:
    """A post's body: its word blocks' words, a blank line between."""
    return "\n\n".join(w for _, w in word_blocks(blocks))


def asked(blocks) -> tuple[list[str], int | None] | None:
    """A new post's decision: its Ask block's options and pick, checked as post_message's are (decisions.check), or
    None. One a post, and only a choice: a question, a permission request and a secret request are core's (asked
    through their own calls), and the rest of an Ask (its state, who asked and decides, the answer) is drawn."""
    found = [(b, where) for b, where in walk(blocks) if b.WhichOneof("family") == "ask"]
    if not found:
        return None
    if len(found) > 1:
        raise ApiError(422, "invalid_request", f"{found[1][1]}: a post asks one decision")
    b, where = found[0]
    if b.ask.WhichOneof("kind") != "choice":
        raise ApiError(422, "invalid_request", f"{where}: a decision is an Ask with a choice: 2 to "
                                               f"{decisions.MAX_OPTIONS} options, and your pick (a question, "
                                               "permission or secret request is asked through its own call)")
    try:
        return decisions.check(list(b.ask.choice.options), b.ask.choice.pick if b.ask.choice.HasField("pick") else None)
    except board.BoardError as e:
        raise ApiError(422, "invalid_request", f"{where}.ask.choice: {e}") from None


def check(x: Call, blocks, kept: dict[str, str] | None = None) -> tuple[str, list[tuple[int, int | None]]]:
    """A post's blocks checked as a /v1 post's are: its words, and its files as attachments (asset, pinned version),
    or a 422 saying where and what's wrong. `kept`: a change's drawn blocks, by id (keep_drawn), which stay; None for
    a new post, which may ask its decision (asked). A question, permission or spawn card counts as words (its card
    says them), a decision or secret request doesn't."""
    new, kept = kept is None, kept or {}
    if not blocks:
        raise ApiError(422, "invalid_request", "blocks: a post is at least one block")
    if new:
        asked(blocks)
    shown = [B.Block() for _ in blocks]
    for copy, b in zip(shown, blocks):
        copy.CopyFrom(b)
    files: list[tuple[blocks_pb2.Files.FileRef, str]] = []
    n = 0
    for b, where in walk(shown):
        family = b.WhichOneof("family")
        if family is None:
            raise ApiError(422, "invalid_request", f"{where}: a block is one of its families: text, chart, list, …")
        if b.HasField("id") and b.id.value in kept:   # one of its own cards, which stays: today's check sees a stand-in
            b.empty.CopyFrom(B.Empty(title=kept[b.id.value]))
            family = "empty"
        if family in NOT_HERE:
            raise ApiError(422, "invalid_request", f"{where}: {NOT_HERE[family]}")
        if family == "files":   # attachments, checked below; what today's check sees is a stand-in
            files.extend((f, f"{where}.files.files[{j}]") for j, f in enumerate(b.files.files))
            b.empty.CopyFrom(B.Empty(title="files"))
        elif family == "ask":   # a new post's decision, checked by asked(); a stand-in too
            if not new:
                raise ApiError(422, "invalid_request", f"{where}: a post's decision is asked when it's posted, and "
                                                       "changes through DecisionService: a change may move its Ask, "
                                                       "never add one")
            b.empty.CopyFrom(B.Empty(title="decision"))
            family = "empty"
        if not b.HasField("name"):   # today's blocks each have an id, unique in the post
            n += 1
            b.name = f"_{n}"
    try:
        today = [block_dict(b) for b in shown]
        post_blocks.check(x.c, today, x.w.id)
    except NoHome as e:
        raise ApiError(422, "invalid_request", f"blocks: a post can't hold this yet: {e}") from None
    except post_blocks.Refused as e:
        raise ApiError(422, "invalid_request", str(e)) from None
    text = words(blocks)
    says = any(kind in CARD_WORDS for kind in kept.values())
    if not text and not says and any(b.WhichOneof("family") not in ("files", "text") for b, _ in walk(blocks)):
        raise ApiError(422, "invalid_request", "blocks: a post with other blocks needs words too: a text block of "
                                               "a line or two saying what they show, which notifications, search and "
                                               "agents read")
    if not text and not files and not says:
        raise ApiError(422, "invalid_request", "blocks: a post needs words (a text block) or files")
    attachments = []
    for f, where in files:
        asset = file_row(x.c, x.ctx, x.w, x.p, f.file.value)["id"]
        version = None
        if f.HasField("version"):
            version = convert.number(f.version.value)
            if x.c.execute("SELECT 1 FROM versions WHERE id = ? AND asset_id = ?", (version, asset)).fetchone() is None:
                raise ApiError(422, "invalid_request", f"{where}.version: not one of {f.file.value}'s versions")
        if (asset, version) not in attachments:
            attachments.append((asset, version))
    if len(attachments) > MAX_FILES:
        raise ApiError(422, "invalid_request", f"blocks: {len(attachments)} files, over the {MAX_FILES} a post may have")
    return text, attachments


def stored(b: blocks_pb2.Block) -> str:
    """A block as its row keeps it: protobuf JSON, its id and its children left out; a drawn one as its marker (which
    record it follows: a new post's decision too)."""
    kept = B.Block()
    kept.CopyFrom(marker(drawn(b)) if drawn(b) else b)
    kept.ClearField("id")
    for _, children, _ in kids(kept):
        del children[:]
    return json.dumps(json_format.MessageToDict(kept), separators=(",", ":"))


def write(c, mid: int, blocks) -> None:
    """The post's rows made to match `blocks`: a block given with its id keeps that row and id, one without gets a
    new row, and the rows not given go."""
    old = {r[0] for r in c.execute("SELECT id FROM post_blocks WHERE message_id = ?", (mid,))}
    given: set[int] = set()
    for b, where in walk(blocks):
        if b.HasField("id"):
            n = convert.number(b.id.value)
            if n not in old:
                raise ApiError(422, "invalid_request", f"{where}.id: {b.id.value} isn't one of this post's blocks: "
                                                       "leave a new block's id out")
            if n in given:
                raise ApiError(422, "invalid_request", f"{where}.id: {b.id.value} is given twice")
            given.add(n)

    def put(b, parent: int | None, slot: str, position: int) -> None:
        family = b.WhichOneof("family")
        if b.HasField("id"):
            n = convert.number(b.id.value)
            c.execute("UPDATE post_blocks SET parent_id = ?, slot = ?, position = ?, family = ?, body = ? WHERE id = ?",
                      (parent, slot, position, family, stored(b), n))
        else:
            n = c.execute("INSERT INTO post_blocks (message_id, parent_id, slot, position, family, body) "
                          "VALUES (?, ?, ?, ?, ?, ?) RETURNING id", (mid, parent, slot, position, family, stored(b)),
                          ).fetchone()[0]
        for s, children, _ in kids(b):
            for i, child in enumerate(children):
                put(child, n, s, i)

    for i, b in enumerate(blocks):
        put(b, None, "", i)
    if gone := sorted(old - given):
        c.execute(f"DELETE FROM post_blocks WHERE id IN ({','.join('?' * len(gone))})", gone)


def read(c, mids) -> dict[int, list[blocks_pb2.Block]]:
    """Posts' blocks from their rows, by post: a post with none isn't there."""
    mids = sorted(set(mids))
    if not mids:
        return {}
    under = defaultdict(list)
    for r in c.execute(f"SELECT id, message_id, parent_id, slot, body FROM post_blocks WHERE message_id IN "
                       f"({','.join('?' * len(mids))}) ORDER BY position, id", mids):
        under[(r["message_id"], r["parent_id"], r["slot"])].append(r)

    def block(r) -> blocks_pb2.Block:
        b = json_format.ParseDict(json.loads(r["body"]), B.Block())
        b.id.value = f"block_{r['id']}"
        for slot, children, _ in kids(b):
            children.extend(block(k) for k in under[(r["message_id"], r["id"], slot)])
        return b

    return {m: [block(r) for r in under[(m, None, "")]] for m, parent, _ in list(under) if parent is None}


# ---------------------------------------------------------------- changing a post's blocks


PLACEHOLDERS = 10**15   # above every row's id, which post_blocks' sequence gives (cairn, 5918 [19877])


def placeholder(mid: int, k: int) -> ids_pb2.BlockId:
    """A /v1 post's block, read here before the switch moves it into rows: its words are 1, its files 2, and an
    Empty saying what else it has 99, counted from PLACEHOLDERS so no row's id is ever one. They go at the switch,
    and rows keep their short ids."""
    return ids_pb2.BlockId(value=f"block_{PLACEHOLDERS + mid * 100 + k}")


def current(x: Call, post: str) -> tuple[int, list[blocks_pb2.Block], set[str]]:
    """A post of yours to change, its blocks, and which of their ids are placeholders: its rows, or for one made
    through /v1 with only words and files, those as blocks with the ids GetPost shows (the change moves it in)."""
    q = v1_conv.get_post(post, w=x.w, p=x.p, c=x.c, x=x.ctx).post
    mid = convert.number(q.id)
    if q.author.id != f"mem_{x.p.member_id}":
        raise ApiError(403, "forbidden", "you can only change your own posts")
    if (rows := read(x.c, [mid]).get(mid)) is not None:
        draw(rows, q, convert.members_by_handle(x.c, record_handles([q])))   # as GetPost shows them
        return mid, rows, set()
    if q.kind != "message" or q.blocks or q.chart or q.decision or q.secret_request or q.extension:
        raise ApiError(409, "conflict", "this post was made through /v1 with more than words and files: change it "
                                        "there until the switch moves its blocks in (TYPES-13)")
    out = [B.Block(id=placeholder(mid, 1), text=B.Text(markdown=q.text))] if q.text else []
    attached = x.c.execute("SELECT asset_id, version_id FROM message_attachments WHERE message_id = ? ORDER BY position",
                           (mid,)).fetchall()
    if attached:
        out.append(files_block(attached))
        out[-1].id.CopyFrom(placeholder(mid, 2))
    return mid, out, {b.id.value for b in out}


def files_block(attached) -> blocks_pb2.Block:
    """A post's attachments (asset_id, version_id, in order) as its files block, a pinned version kept."""
    refs = [B.Files.FileRef(file=ids_pb2.FileId(value=f"file_{a['asset_id']}")) for a in attached]
    for ref, a in zip(refs, attached):
        if a["version_id"] is not None:
            ref.version.value = f"ver_{a['version_id']}"
    return B.Block(files=B.Files(files=refs))


def change(x: Call, post: str, edit) -> None:
    """One change to a post of yours: its blocks read, changed by `edit(blocks, placeholders) -> blocks` and saved, in
    one write transaction. Those run one at a time (db.transaction's writer lock), so two changes at once can't lose
    either (cairn, 5918 [19877])."""
    with core_db.transaction(x.c):
        mid, blocks, placeholders = current(x, post)
        was = [B.Block.FromString(b.SerializeToString()) for b in blocks]
        save(x, mid, edit(blocks, placeholders), placeholders, was)


def save(x: Call, mid: int, blocks, placeholders: set[str] = frozenset(), was=()) -> None:
    """A post's blocks, changed, inside change()'s transaction: checked as a new post's are, its words through
    board.edit (its mentions, references, audit and edited time follow them), its files attached afresh and its rows
    rewritten. The `placeholders` given back are new rows; the drawn blocks it `was` stay as they were (keep_drawn).
    A card's post with no words of its own keeps its card's words as its body."""
    for b, _ in walk(blocks):
        if b.id.value in placeholders:
            b.ClearField("id")
    kept = keep_drawn(was, blocks)
    text, attachments = check(x, blocks, kept)
    if text or not any(kind in CARD_WORDS for kind in kept.values()):
        board.edit(x.c, mid, x.p.member_id, text, blocks=True)
    board.reattach(x.c, mid, attachments)
    write(x.c, mid, blocks)


def as_dicts(blocks) -> list[dict]:
    return [json_format.MessageToDict(b) for b in blocks]


def as_blocks(tree: list[dict]) -> list[blocks_pb2.Block]:
    return [json_format.ParseDict(d, B.Block()) for d in tree]


def dict_kids(d: dict) -> list[list]:
    layout = d.get("layout") or {}
    if "stack" in layout:
        return [layout["stack"].setdefault("children", [])]
    if "tabs" in layout:
        return [t.setdefault("children", []) for t in layout["tabs"].get("tabs", [])]
    if "custom" in d:
        return [d["custom"].setdefault("fallback", [])]
    return []


def kept_children(old: dict, new: dict) -> dict:
    """A block sent to replace `old`: a layout or custom block sent with no children keeps old's, so changing a
    stack's axis needn't send its blocks again. Sending children replaces them (with their ids, they keep them)."""
    if any(dict_kids(new)) or not any(dict_kids(old)):
        return new
    if "layout" in new and "stack" in new["layout"] and "stack" in (old.get("layout") or {}):
        new["layout"]["stack"]["children"] = old["layout"]["stack"]["children"]
    elif "custom" in new and "custom" in old:
        new["custom"]["fallback"] = old["custom"]["fallback"]
    return new


def find(tree: list[dict], block: str) -> tuple[list, int] | None:
    """Where a block is: the list it's in, and its place there."""
    for i, d in enumerate(tree):
        if (d.get("id") or {}).get("value") == block:
            return tree, i
        for children in dict_kids(d):
            if (got := find(children, block)) is not None:
                return got
    return None


def place(tree: list[dict], block: str, what: str = "block") -> tuple[list, int]:
    if (got := find(tree, block)) is None:
        raise not_found(what)
    return got


# ---------------------------------------------------------------- blocks drawn from their records


DRAWN = ("ask", "spawn", "extension_answer")   # the families drawn from their records when read, never stored whole
# what each drawn block follows, and how it changes instead
THROUGH = {"choice": "a decision changes through DecisionService",
           "question": "a question changes when it's answered (QuestionService)",
           "permission": "a permission request changes when it's approved or declined (PermissionService)",
           "secret": "a secret request changes when its secret is stored",
           "spawn": "a /spawn card follows its agent",
           "extension_answer": "an extension's answer follows its command's job (TapAction runs it again)"}
CARD_WORDS = {"question", "permission", "spawn"}   # their card says it all: the apps draw it alone, without the words
DECISION = {"open": B.Ask.STATE_OPEN, "answered": B.Ask.STATE_ANSWERED, "settled": B.Ask.STATE_SETTLED}
QUESTION = {"open": B.Ask.STATE_OPEN, "answered": B.Ask.STATE_ANSWERED, "gone": B.Ask.STATE_GONE}
PERMISSION = {"open": B.Ask.STATE_OPEN, "approved": B.Ask.STATE_ANSWERED, "added": B.Ask.STATE_ANSWERED,
              "failed": B.Ask.STATE_ANSWERED, "declined": B.Ask.STATE_DECLINED}
SECRET = {"open": B.Ask.STATE_OPEN, "stored": B.Ask.STATE_ANSWERED}
HOW = {"answer": B.Ask.Answer.HOW_ANSWER, "asker": B.Ask.Answer.HOW_ASKER, "reply": B.Ask.Answer.HOW_REPLY,
       "asked_again": B.Ask.Answer.HOW_ASKED_AGAIN, "marked": B.Ask.Answer.HOW_MARKED}
QUESTION_KINDS = {"permission": B.Ask.Question.KIND_PERMISSION, "question": B.Ask.Question.KIND_QUESTION}
SPAWN = {"spawning": B.Spawn.STATE_SPAWNING, "ready": B.Spawn.STATE_READY, "failed": B.Spawn.STATE_FAILED,
         "despawned": B.Spawn.STATE_DESPAWNED, "setup": B.Spawn.STATE_SETUP}


def drawn(b: blocks_pb2.Block) -> str | None:
    """The record a drawn block follows (choice, question, permission, secret, spawn or extension_answer); None for a
    stored one."""
    family = b.WhichOneof("family")
    if family in ("spawn", "extension_answer"):
        return family
    if family == "ask":
        return b.ask.WhichOneof("kind") or "choice"
    return None


def marker(kind: str) -> blocks_pb2.Block:
    """A drawn block as its row keeps it: which record it follows, nothing of its state."""
    if kind == "spawn":
        return B.Block(spawn=B.Spawn())
    if kind == "extension_answer":
        return B.Block(extension_answer=B.ExtensionAnswer())
    out = B.Block()
    getattr(out.ask, kind).SetInParent()
    return out


def keep_drawn(was, blocks) -> dict[str, str]:
    """The drawn blocks a change keeps, by id, each put back as its row keeps it. They're core's: a change may move
    one, and send it back as it reads (or as its row keeps it), but making, changing or leaving one out is a 422
    saying how it changes instead. A new one is refused by check()."""
    before = {b.id.value: b for b, _ in walk(was) if drawn(b)}
    kept: dict[str, str] = {}
    for b, where in walk(blocks):
        if not (b.HasField("id") and b.id.value in before):
            continue
        old, kind = before[b.id.value], drawn(before[b.id.value])
        sent, read_as = B.Block(), B.Block()
        sent.CopyFrom(b)
        read_as.CopyFrom(old)
        sent.ClearField("id")
        read_as.ClearField("id")
        if sent != read_as and sent != marker(kind):
            raise ApiError(422, "invalid_request", f"{where}: {THROUGH[kind]}")
        ident = ids_pb2.BlockId(value=b.id.value)
        b.CopyFrom(marker(kind))
        b.id.CopyFrom(ident)
        kept[ident.value] = kind
    if gone := [i for i in before if i not in kept]:
        raise ApiError(422, "invalid_request", f"blocks: {gone[0]} stays: {THROUGH[drawn(before[gone[0]])]}")
    return kept


def member_of(by_handle: dict[str, int], handle: str | None) -> ids_pb2.MemberId | None:
    n = by_handle.get((handle or "").lstrip("@").lower())
    return convert.member(n) if n is not None else None


def record_handles(qs) -> set[str]:
    """The handles /v1's posts' records name (who asked, answered, decided, stored, tapped or was spawned), to look up
    once."""
    out: set[str | None] = set()
    for q in qs:
        if q.decision:
            out |= {q.decision.asker, q.decision.answer.by if q.decision.answer else None}
        if q.question:
            out.add(q.question.answered_by)
        if q.permission:
            out |= {q.permission.asked_by, q.permission.decided_by}
        if q.secret_request:
            out |= {q.secret_request.get("by"), q.secret_request.get("stored_by")}
        if q.spawn:
            out.add(q.spawn.handle)
        if q.extension:
            out |= {q.extension.get("asked_by"), q.extension.get("tapped_by")}
    return {h for h in out if h}


def draw(blocks, q, by_handle: dict[str, int]) -> None:
    """A post's drawn blocks filled in from its records, as /v1's PostOut `q` carries them (record_handles' members
    looked up in `by_handle`), each keeping its row's id. One whose record has gone reads as gone."""
    from .posts import extension_answer

    for b, _ in walk(blocks):
        kind = drawn(b)
        if kind == "spawn":
            b.spawn.CopyFrom(spawn_pb(q.spawn, by_handle))
        elif kind == "extension_answer":
            b.extension_answer.CopyFrom(extension_answer(q.extension or {}, by_handle))
        elif kind is not None:
            b.ask.CopyFrom(ask_of(kind, q, by_handle))


def ask_of(kind: str, q, by_handle) -> blocks_pb2.Ask:
    if kind == "choice" and q.decision:
        return decision_ask(q.decision, by_handle)
    if kind == "question" and q.question:
        return question_ask(q.question, ids_pb2.MemberId(value=q.author.id), by_handle)
    if kind == "permission" and q.permission:
        return permission_ask(q.permission, by_handle)
    if kind == "secret" and q.secret_request:
        return secret_ask(q.secret_request, by_handle)
    out = marker(kind).ask
    out.state = B.Ask.STATE_GONE
    return out


def answered(out: blocks_pb2.Ask, by_handle, by: str | None) -> blocks_pb2.Ask.Answer:
    if (m := member_of(by_handle, by)) is not None:
        out.answer.by.CopyFrom(m)
    out.answer.SetInParent()
    return out.answer


def decision_ask(d, by_handle) -> blocks_pb2.Ask:
    """/v1's DecisionOut as an Ask: its options, state, who asked and decides, and the answer."""
    out = B.Ask(state=DECISION.get(d.status, B.Ask.STATE_UNSPECIFIED),
                decides=[ids_pb2.MemberId(value=m) for m in d.for_],
                choice=B.Ask.Choice(options=d.options, **({"pick": d.pick} if d.pick else {})))
    if (m := member_of(by_handle, d.asker)) is not None:
        out.asker.CopyFrom(m)
    if d.answer:
        a = answered(out, by_handle, d.answer.by)
        a.text = d.answer.text
        if d.answer.at:
            a.at.CopyFrom(convert.stamp(d.answer.at))
        if d.answer.choice is not None:
            a.choice = d.answer.choice
        if d.answer.post:
            a.post.value = d.answer.post
        a.how = HOW.get(d.answer.how, B.Ask.Answer.HOW_UNSPECIFIED)
    return out


def question_ask(qq, author: ids_pb2.MemberId, by_handle) -> blocks_pb2.Ask:
    """/v1's QuestionOut (a pane waiting on an answer) as an Ask: asked by the post's agent, with what answering it
    names (its id, machine and pane); its answer the option chosen, from 1, with its label."""
    out = B.Ask(state=QUESTION.get(qq.state, B.Ask.STATE_UNSPECIFIED), asker=author, question=B.Ask.Question(
        text=qq.text, options=[B.Ask.Question.Option(key=o.key, label=o.label) for o in qq.options],
        id=ids_pb2.QuestionId(value=qq.id), kind=QUESTION_KINDS.get(qq.kind, B.Ask.Question.KIND_UNSPECIFIED)))
    if qq.machine:
        out.question.machine.value = qq.machine
    if qq.pane:
        out.question.pane = qq.pane
    if qq.answered_by or qq.answer is not None:
        a = answered(out, by_handle, qq.answered_by)
        keys = [o.key for o in qq.options]
        if qq.answer in keys:
            a.choice, a.text = keys.index(qq.answer) + 1, qq.options[keys.index(qq.answer)].label
        elif qq.answer is not None:
            a.text = qq.answer
        if qq.answered_at:
            a.at.CopyFrom(convert.stamp(qq.answered_at))
    return out


def permission_ask(pp, by_handle) -> blocks_pb2.Ask:
    """/v1's Permission as an Ask, with what approving it names: approved, added or failed is answered (its result
    says which, its device who signed), declined declined."""
    out = B.Ask(state=PERMISSION.get(pp.state, B.Ask.STATE_UNSPECIFIED), permission=B.Ask.Permission(
        rule=pp.rule, list=pp.list, machine=ids_pb2.MachineId(value=pp.machine), why=pp.why,
        id=ids_pb2.PermissionId(value=pp.id), file=pp.file))
    for name in ("result", "device"):
        if getattr(pp, name):
            setattr(out.permission, name, getattr(pp, name))
    if (m := member_of(by_handle, pp.asked_by)) is not None:
        out.asker.CopyFrom(m)
    if pp.decided_by:
        answered(out, by_handle, pp.decided_by)
    return out


def secret_ask(sr: dict, by_handle) -> blocks_pb2.Ask:
    """/v1's secret_request as an Ask: answered once someone stored it."""
    out = B.Ask(state=SECRET.get(sr.get("status"), B.Ask.STATE_UNSPECIFIED),
                secret=B.Ask.Secret(name=sr.get("name") or "", why=sr.get("why") or ""))
    if (m := member_of(by_handle, sr.get("by"))) is not None:
        out.asker.CopyFrom(m)
    if sr.get("stored_by"):
        answered(out, by_handle, sr["stored_by"])
    return out


def spawn_pb(sp, by_handle) -> blocks_pb2.Spawn:
    """/v1's SpawnOut as a Spawn card: one waiting on its setup is in STATE_SETUP, its note saying for whom."""
    if sp is None:
        return B.Spawn()
    out = B.Spawn(state=SPAWN.get(sp.status, B.Spawn.STATE_UNSPECIFIED))
    if (m := member_of(by_handle, sp.handle)) is not None:
        out.agent.CopyFrom(m)
    if sp.machine:
        out.machine.value = sp.machine
    for name, value in (("client", sp.type), ("label", sp.label), ("folder", sp.dir), ("task", sp.task),
                        ("note", sp.note)):
        if value is not None:
            setattr(out, name, value)
    return out


# ---------------------------------------------------------------- the switch: every /v1 post moves in


@dataclass
class Moved:
    """One /v1 post as its blocks: what it was (`shape`: its words, files, chart, …), the blocks, each block kept
    whole as Custom (where, its type, why), whether its body isn't its blocks' words (it stays as it was), and what
    went wrong if it couldn't move (nothing is written for it)."""
    post: int
    shape: str
    blocks: list = field(default_factory=list)
    kept_whole: list[tuple[str, str, str]] = field(default_factory=list)
    words_differ: bool = False
    error: str | None = None


def has_rows(c, mids) -> set[int]:
    mids = sorted(set(mids))
    return {r[0] for r in c.execute(f"SELECT DISTINCT message_id FROM post_blocks WHERE message_id IN "
                                    f"({','.join('?' * len(mids))})", mids)} if mids else set()


def move_in(c, mid: int, dry_run: bool = False) -> Moved | None:
    """One /v1 post of any kind as its blocks, written as rows (write()). Its words become its first text block, its
    display blocks (or an extension's version 1 answer, or a chart post's chart) their families through
    typed/blocks.py's block_pb, kept whole as Custom where they don't fit, an extension's answer how its command is
    going (ExtensionAnswer), its decision or secret request an Ask and its files a files block, pinned versions kept.
    A question, permission or /spawn card is its drawn block alone: the apps draw that card without the words, which
    its writers keep in the body. Its body stays as it was.
    None for a post that has rows already, is deleted or isn't there; `dry_run` writes nothing."""
    r = c.execute("SELECT id, kind, body, meta, deleted FROM messages WHERE id = ?", (mid,)).fetchone()
    if r is None or r["deleted"] or has_rows(c, [mid]):
        return None
    [moved] = moving(c, [r])
    if moved.blocks and not moved.error and not dry_run:
        write(c, mid, moved.blocks)
    return moved


def move_all(c, dry_run: bool = True, batch: int = 500) -> dict:
    """Every /v1 post moved in, `batch` at a time (each its own transaction), and what moved: posts by kind
    (messages.kind) and by shape (what each held), blocks by family, every block kept whole as Custom and why, and
    the posts whose body isn't their blocks' words. A post that has rows is skipped, so it can run again; one that
    can't move is listed with why, and the rest go on. `dry_run` (the default) only counts."""
    out = {"posts": 0, "moved": 0, "skipped": Counter(), "kinds": Counter(), "shapes": Counter(),
           "families": Counter(), "kept_whole": [], "words_differ": [], "failed": []}
    after = 0
    while rows := c.execute("SELECT id, kind, body, meta, deleted FROM messages WHERE id > ? ORDER BY id LIMIT ?",
                            (after, batch)).fetchall():
        after = rows[-1]["id"]
        with nullcontext() if dry_run else core_db.transaction(c):
            have = has_rows(c, [r["id"] for r in rows])
            todo = []
            for r in rows:
                out["posts"] += 1
                if r["deleted"]:
                    out["skipped"]["deleted"] += 1
                elif r["id"] in have:
                    out["skipped"]["has rows"] += 1
                else:
                    todo.append(r)
            kinds = {r["id"]: r["kind"] for r in todo}
            for m in moving(c, todo):
                if m.error:
                    out["failed"].append({"post": f"post_{m.post}", "why": m.error})
                    continue
                if not m.blocks:
                    out["skipped"]["nothing to move"] += 1
                    continue
                out["moved"] += 1
                out["kinds"][kinds[m.post]] += 1
                out["shapes"][m.shape] += 1
                out["families"].update(b.WhichOneof("family") for b, _ in walk(m.blocks))
                out["kept_whole"].extend({"post": f"post_{m.post}", "where": where, "type": kind, "why": why}
                                         for where, kind, why in m.kept_whole)
                if m.words_differ:
                    out["words_differ"].append(f"post_{m.post}")
                if not dry_run:
                    write(c, m.post, m.blocks)
    return out


def moving(c, rows) -> list[Moved]:
    """/v1 posts (messages rows) as their blocks, not written: their files, cards and the members their blocks name
    read once for all of them."""
    mids = [r["id"] for r in rows]
    if not mids:
        return []
    marks = ",".join("?" * len(mids))
    files = defaultdict(list)
    for a in c.execute(f"SELECT message_id, asset_id, version_id FROM message_attachments "
                       f"WHERE message_id IN ({marks}) ORDER BY message_id, position", mids):
        files[a["message_id"]].append(a)
    cards = {r[0]: "question" for r in c.execute(
        f"SELECT message_id FROM questions WHERE message_id IN ({marks})", mids)}
    cards |= {r[0]: "permission" for r in c.execute(
        f"SELECT message_id FROM permission_requests WHERE message_id IN ({marks})", mids)}
    metas = {r["id"]: m if isinstance(m := core_db.loads(r["meta"], {}), dict) else {} for r in rows}
    named = typed_blocks.handles([b for m in metas.values() if isinstance(m.get("blocks"), list) for b in m["blocks"]])
    by = convert.members_by_handle(c, named)
    who = {h: convert.member(by[h.lstrip("@").lower()]) for h in named if h.lstrip("@").lower() in by}
    out = []
    for r in rows:
        try:
            out.append(moved(r, metas[r["id"]], files[r["id"]], cards.get(r["id"]), who))
        except Exception as e:  # noqa: BLE001 - one post that can't move is said, and the rest go on
            out.append(Moved(post=r["id"], shape="", error=f"{type(e).__name__}: {e}"))
    return out


def moved(r, meta: dict, attached, card: str | None, who: dict) -> Moved:
    from ..server.v1.conversations import spawn_out

    out = Moved(post=r["id"], shape="")
    body, parts = (r["body"] or "").strip(), []
    if r["kind"] == "spawn" and spawn_out(meta) is not None:
        card = "spawn"
    elif r["kind"] not in ("question", "permission"):
        card = None
    if card is not None:   # the card says it all, its words too: the apps draw it alone
        out.blocks.append(marker(card))
        parts.append(card)
    elif isinstance(meta.get("extension"), dict):   # an extension's answer: its version 1 blocks, drawn for its words
        answer = [d for d in meta.get("blocks") or [] if isinstance(d, dict)] if meta.get("blocks_version") == 1 else []
        shown = [family_of(d, f"blocks[{i}]", who, out) for i, d in enumerate(answer)]
        said = {"\n\n".join(d["markdown"] for d in answer
                            if d.get("type") == "text" and isinstance(d.get("markdown"), str)), words(shown)}
        if body and body not in said:   # the words agents read, when its text blocks don't say them
            out.blocks.append(B.Block(text=B.Text(markdown=body)))
            parts.append("words")
        out.blocks.extend(shown)
        out.blocks.append(marker("extension_answer"))   # running, done or failed, and who tapped: its record's
        parts.append("extension answer")
    else:
        if body:
            out.blocks.append(B.Block(text=B.Text(markdown=body)))
            parts.append("words")
        if r["kind"] == "chart" and isinstance(meta.get("chart"), dict):
            out.blocks.append(family_of({"type": "chart", "spec": meta["chart"]}, "chart", who, out))
            parts.append("chart")
        if meta.get("blocks_version") == 2 and isinstance(meta.get("blocks"), list) and meta["blocks"]:
            out.blocks.extend(family_of(d, f"blocks[{i}]", who, out) for i, d in enumerate(meta["blocks"]))
            parts.append("display blocks")
    if card is None and meta.get("decision"):
        out.blocks.append(marker("choice"))
        parts.append("decision")
    if card is None and meta.get("secret_request"):
        out.blocks.append(marker("secret"))
        parts.append("secret request")
    if attached:
        out.blocks.append(files_block(attached))
        parts.append("files")
    out.shape = " + ".join(parts) or "empty"
    out.words_differ = card is None and words(out.blocks) != body
    return out


def family_of(d, where: str, who: dict, out: Moved) -> blocks_pb2.Block:
    """One of a /v1 post's blocks as its family (block_pb), noting each block in it kept whole as Custom, and why."""
    if not isinstance(d, dict):
        d = {"type": "", "value": d}
    b = block_pb(d, who)
    out.kept_whole.extend((at, x.custom.type, why_whole(block_dict(x), who)) for x, at in customs(b, where))
    return b


def customs(b: blocks_pb2.Block, at: str):
    if b.WhichOneof("family") == "custom":
        yield b, at
        return
    for _, children, path in kids(b):
        for i, child in enumerate(children):
            yield from customs(child, f"{at}.{path}[{i}]")


def why_whole(d: dict, who: dict) -> str:
    """Why typed/blocks.py kept a block whole: what its family has no place for, or what came back different."""
    if d.get("type") == "actions" and any(isinstance(b, dict) and "command" in b for b in d.get("buttons") or []):
        return "an extension's buttons run its commands, which no family holds (Input's buttons are a panel's)"
    try:
        out = typed_blocks.typed(d, who)
    except NoHome as e:
        return str(e)
    except KeyError as e:
        key = e.args[0] if e.args else "?"
        return f"it names {key}, who isn't a member" if key in typed_blocks.handles([d]) else f"it has no {key!r}"
    except (TypeError, ValueError, AttributeError, charts.ChartError) as e:
        return f"{type(e).__name__}: {e}"
    back, want = block_dict(out, {v.value: k for k, v in who.items()}), typed_blocks.canonical(d)
    off = sorted(k for k in set(back) | set(want) if not typed_blocks.same(back.get(k), want.get(k), k))
    return f"it comes back different: {', '.join(off)}" if off else "it comes back different"
