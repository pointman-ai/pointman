"""A post's blocks as rows (TYPES-13, docs/dev/types.md). post_blocks keeps each block with its id from the table's
own sequence, so a block keeps its id through edits and moves; a layout's children (each tab's) and a custom block's
fallback are rows under it, each with its own id.

Every post is its rows, from the switch (TYPES-12): a new one gets them as it's made (board.post: made), a card its
record makes later adds its own (carded), and what core changes after posting rewrites them in the same transaction
(rewrite: a chart redrawn, an extension's answer, a sync's new files; renamed, unfiled). The posts made before the
switch moved in at it (typed/movein.py). Nothing reads or writes messages.meta's display blocks.

A post holds what a /v1 post may: its words (text blocks), its files (files blocks, each one the author can see,
attached as /v1 attaches them) and the display blocks /v1's post_blocks.check takes, checked by that same check. Its
body is its words, every text block's that isn't a heading, in order: what search, notifications and agents read.

Three families are drawn from their records when read, never stored whole (DRAWN; shipwright, 5918 [19928]): an Ask
(a decision, a question, a permission request, a secret request), a Spawn card and an ExtensionAnswer (how an
extension's command is going). Their state changes after posting, so their rows keep only their place, id and which
record they follow, and each read fills them in from it. They're core's: a change may move one, never make, change or
delete one. The one a post may bring is its decision (TYPES-7, shipwright 5918 [20293]): a new post's Ask with a
choice, checked as /v1's decision options are (asked), which becomes the post's decision, its row a marker."""

from __future__ import annotations

import json
from collections import defaultdict

from google.protobuf import json_format

from pointman.v1 import blocks_pb2, refs_pb2

from ..server import answer, board, charts, decisions, post_blocks
from ..server import db as core_db
from ..server.v1 import conversations as v1_conv
from ..server.v1.common import ApiError, not_found
from ..server.v1.files import file_row
from . import blocks as typed_blocks, convert, refs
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
    """A new post's decision: its Ask block's options and pick, checked as /v1's are (decisions.check), or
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
        commanded(blocks)
    shown = [B.Block() for _ in blocks]
    for copy, b in zip(shown, blocks):
        copy.CopyFrom(b)
    files: list[tuple[blocks_pb2.Files.FileRef, str]] = []
    n = 0
    for b, where in walk(shown):
        family = b.WhichOneof("family")
        if family is None:
            raise ApiError(422, "invalid_request", f"{where}: a block is one of its families: text, chart, list, …")
        if b.id and b.id in kept:   # one of its own cards, which stays: today's check sees a stand-in
            b.empty.CopyFrom(B.Empty(title=kept[b.id]))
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
    except charts.ChartError:
        raise ApiError(422, "invalid_request", chart_wrong(shown)) from None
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
        asset = file_row(x.c, x.ctx, x.w, x.p, f.file.id)["id"]
        version = None
        if f.HasField("version"):
            version = convert.number(f.version.id)
            if x.c.execute("SELECT 1 FROM versions WHERE id = ? AND asset_id = ?", (version, asset)).fetchone() is None:
                raise ApiError(422, "invalid_request", f"{where}.version: not one of {f.file.id}'s versions")
        if (asset, version) not in attachments:
            attachments.append((asset, version))
    if len(attachments) > MAX_FILES:
        raise ApiError(422, "invalid_request", f"blocks: {len(attachments)} files, over the {MAX_FILES} a post may have")
    return text, attachments


def commanded(blocks) -> None:
    """A new post whose words are a /command is those words alone: the command runs and its blocks would be lost, so
    a post with others is refused, as it was before the switch."""
    from ..server import ext_commands   # (it imports this module's importers)

    text = words(blocks)
    if text and ext_commands.parse(text) is not None and (
            len(blocks) > 1 or blocks[0].WhichOneof("family") != "text"):
        raise ApiError(422, "invalid_request", "blocks: a /command runs as its words alone, so blocks beside it "
                                               "would be lost: post the command without them")


def chart_wrong(shown) -> str:
    """Where a post's chart is wrong and why, as post_blocks says it: `blocks[1].spec.encoding.x: CODE: message`."""
    for b, where in walk(shown):
        if b.WhichOneof("family") != "chart":
            continue
        try:
            block_dict(b)
        except charts.ChartError as e:
            return f"{where}.spec{'.' + e.path if e.path else ''}: {e.code.value}: {e.message}"
    return "blocks: a chart doesn't check"


def stored(b: blocks_pb2.Block) -> str:
    """A block as its row keeps it: protobuf JSON, its id and its children left out; a drawn one as its marker (which
    record it follows: a new post's decision too)."""
    kept = B.Block()
    kept.CopyFrom(marker(drawn(b)) if drawn(b) else b)
    kept.ClearField("id")
    for _, children, _ in kids(kept):
        del children[:]
    for _, _, ref in refs.refs_in(kept):   # what it names by its id alone, as core keeps it (TYPES-19): its name is
        if ref.id:                         # filled in when it's read, so a rename never leaves an old one
            ref.ClearField("name")
    return json.dumps(json_format.MessageToDict(kept), separators=(",", ":"))


def write(c, mid: int, blocks) -> None:
    """The post's rows made to match `blocks`: a block given with its id keeps that row and id, one without gets a
    new row, and the rows not given go. Never in an archived channel (MB-638): board.writable refuses it."""
    row = c.execute("SELECT channel_id FROM messages WHERE id = ?", (mid,)).fetchone()
    if row is not None:
        board.writable(c, row[0])
    old = {r[0] for r in c.execute("SELECT id FROM post_blocks WHERE message_id = ?", (mid,))}
    given: set[int] = set()
    for b, where in walk(blocks):
        if b.id:
            n = convert.number(b.id)
            if n not in old:
                raise ApiError(422, "invalid_request", f"{where}.id: {b.id} isn't one of this post's blocks: "
                                                       "leave a new block's id out")
            if n in given:
                raise ApiError(422, "invalid_request", f"{where}.id: {b.id} is given twice")
            given.add(n)

    def put(b, parent: int | None, slot: str, position: int) -> None:
        family = b.WhichOneof("family")
        if b.id:
            n = convert.number(b.id)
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
    """Posts' blocks from their rows, by post: a post with none isn't there. A post the answer read with its blocks
    already (posts_page's `block_rows`, answer.py) isn't read again (TYPES-15)."""
    mids = sorted(set(mids))
    if not mids:
        return {}
    have = answer.rows()
    known = {m: have.messages[m]["block_rows"] for m in mids if have and "block_rows" in have.messages.get(m, {})}
    rows = [{"id": n, "message_id": m, "parent_id": parent, "slot": slot, "position": at, "body": body}
            for m, got in known.items() for n, parent, slot, at, body in got or []]
    if rest := [m for m in mids if m not in known]:
        rows += c.execute(f"SELECT id, message_id, parent_id, slot, position, body FROM post_blocks WHERE message_id "
                          f"IN ({','.join('?' * len(rest))})", rest).fetchall()
    under = defaultdict(list)
    for r in sorted(rows, key=lambda r: (r["position"], r["id"])):
        under[(r["message_id"], r["parent_id"], r["slot"])].append(r)

    def block(r) -> blocks_pb2.Block:
        b = json_format.ParseDict(json.loads(r["body"]), B.Block())
        b.id = f"block_{r['id']}"
        for slot, children, _ in kids(b):
            children.extend(block(k) for k in under[(r["message_id"], r["id"], slot)])
        return b

    return {m: [block(r) for r in under[(m, None, "")]] for m, parent, _ in list(under) if parent is None}


# ---------------------------------------------------------------- changing a post's blocks


def current(x: Call, post: str, author: int | None = None) -> tuple[int, list[blocks_pb2.Block]]:
    """A post of yours (or of `author`'s, an extension's robot its node edits for, EXT-231) to change, and its blocks
    as GetPost shows them (its drawn ones filled in)."""
    q = v1_conv.get_post(post, w=x.w, p=x.p, c=x.c, x=x.ctx).post
    mid = convert.number(q.id)
    if q.author.id != f"mem_{author or x.p.member_id}":
        raise ApiError(403, "forbidden", "you can only change your own posts")
    rows = read(x.c, [mid]).get(mid, [])
    by_handle = convert.members_by_handle(x.c, record_handles([q]))
    draw(rows, q, by_handle, spawn_lives(x.c, [q], by_handle))
    for b in rows:   # what they name with both halves, as GetPost gives them and a change sends them back
        refs.fill(b, x)
    return mid, rows


def files_block(attached) -> blocks_pb2.Block:
    """A post's attachments (asset_id, version_id, in order) as its files block, a pinned version kept."""
    refs = [B.Files.FileRef(file=refs_pb2.FileRef(id=f"file_{a['asset_id']}")) for a in attached]
    for ref, a in zip(refs, attached):
        if a["version_id"] is not None:
            ref.version.id = f"ver_{a['version_id']}"
    return B.Block(files=B.Files(files=refs))


def change(x: Call, post: str, edit, author: int | None = None, then=None) -> int:
    """One change to a post of yours: its blocks read, changed by `edit(blocks) -> blocks` and saved, in one write
    transaction. Those run one at a time (db.transaction's writer lock), so two changes at once can't lose either
    (cairn, 5918 [19877]). `author`: the post's author when that isn't the caller (an extension's robot, EXT-231);
    `then(post id)`: more written in the same transaction. The post's id."""
    with core_db.transaction(x.c):
        mid, blocks = current(x, post, author)
        was = [B.Block.FromString(b.SerializeToString()) for b in blocks]
        save(x, mid, edit(blocks), was, author)
        if then is not None:
            then(mid)
    return mid


def save(x: Call, mid: int, blocks, was=(), author: int | None = None) -> None:
    """A post's blocks, changed, inside change()'s transaction: checked as a new post's are, its words through
    board.edit (its mentions, references, audit and edited time follow them), its files attached afresh and its rows
    rewritten. The drawn blocks it `was` stay as they were (keep_drawn). A card's post with no words of its own keeps
    its card's words as its body. A chart redrawn, and nothing else changed, isn't an edit (no edited mark, mentions
    or audit), as board.redraw_chart's isn't: the post's updated time moves, so open apps reload it."""
    kept = keep_drawn(was, blocks)
    text, attachments = check(x, blocks, kept)
    if redrawn(was, blocks):
        x.c.execute("UPDATE messages SET updated_at = ? WHERE id = ?", (core_db.now(), mid))
    elif text or not any(kind in CARD_WORDS for kind in kept.values()):
        board.edit(x.c, mid, author or x.p.member_id, text, blocks=True)
    board.reattach(x.c, mid, attachments)
    write(x.c, mid, blocks)


def redrawn(was, blocks) -> bool:
    """A change to chart blocks alone: the same blocks in the same places, and the only ones that differ charts."""
    old = {b.id: (where, stored(b), b.WhichOneof("family")) for b, where in walk(was)}
    new = {b.id if b.id else None: (where, stored(b), b.WhichOneof("family"))
           for b, where in walk(blocks)}
    if set(old) != set(new) or any(old[k][0] != new[k][0] for k in old):
        return False
    changed = [k for k in old if old[k][1] != new[k][1]]
    return bool(changed) and all(old[k][2] == new[k][2] == "chart" for k in changed)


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
        if d.get("id") == block:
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
LIVE = {"working": B.Spawn.LIVE_WORKING, "needs_you": B.Spawn.LIVE_NEEDS_YOU, "idle": B.Spawn.LIVE_IDLE,
        "online": B.Spawn.LIVE_ONLINE, "offline": B.Spawn.LIVE_OFFLINE}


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
    before = {b.id: b for b, _ in walk(was) if drawn(b)}
    kept: dict[str, str] = {}
    for b, where in walk(blocks):
        if not (b.id and b.id in before):
            continue
        old, kind = before[b.id], drawn(before[b.id])
        sent, read_as = B.Block(), B.Block()
        sent.CopyFrom(b)
        read_as.CopyFrom(old)
        sent.ClearField("id")
        read_as.ClearField("id")
        if sent != read_as and sent != marker(kind):
            raise ApiError(422, "invalid_request", f"{where}: {THROUGH[kind]}")
        ident = b.id
        b.CopyFrom(marker(kind))
        b.id = ident
        kept[ident] = kind
    if gone := [i for i in before if i not in kept]:
        raise ApiError(422, "invalid_request", f"blocks: {gone[0]} stays: {THROUGH[drawn(before[gone[0]])]}")
    return kept


def member_of(by_handle: dict[str, int], handle: str | None) -> refs_pb2.MemberRef | None:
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


def spawn_lives(c, qs, by_handle: dict[str, int]) -> dict[int, str]:
    """The live states of the agents on these posts' READY spawn cards (spawn_live.py), by member id."""
    from ..server import spawn_live

    return spawn_live.live(c, [by_handle.get(q.spawn.handle.lstrip("@").lower()) for q in qs
                               if q.spawn and q.spawn.status == "ready"])


def draw(blocks, q, by_handle: dict[str, int], lives: dict[int, str] | None = None) -> None:
    """A post's drawn blocks filled in from its records, as /v1's PostOut `q` carries them (record_handles' members
    looked up in `by_handle`, a spawn card's agent's live state in `lives`), each keeping its row's id. One whose
    record has gone reads as gone."""
    for b, _ in walk(blocks):
        kind = drawn(b)
        if kind == "spawn":
            b.spawn.CopyFrom(spawn_pb(q.spawn, by_handle, lives or {}))
        elif kind == "extension_answer":
            b.extension_answer.CopyFrom(extension_answer(q.extension or {}, by_handle))
        elif kind is not None:
            b.ask.CopyFrom(ask_of(kind, q, by_handle))


ANSWER_STATES = {"running": B.ExtensionAnswer.STATE_RUNNING, "done": B.ExtensionAnswer.STATE_DONE,
                 "failed": B.ExtensionAnswer.STATE_FAILED}


def extension_answer(e: dict, by_handle: dict[str, int]) -> blocks_pb2.ExtensionAnswer:
    """A post's extension answer as ext_commands.py keeps it (meta's `extension`) as its block."""
    out = B.ExtensionAnswer(extension=refs_pb2.ExtensionRef(id=e.get("id") or ""), name=e.get("name") or "",
                            command=e.get("command") or "", state=ANSWER_STATES.get(e.get("status"), 0),
                            problems=[str(p) for p in e.get("problems") or []])
    if e.get("machine"):
        out.machine.name = e["machine"]
    for name, handle in (("asked_by", e.get("asked_by")), ("tapped_by", e.get("tapped_by"))):
        if handle and handle.lower() in by_handle:
            getattr(out, name).id = f"mem_{by_handle[handle.lower()]}"
    if e.get("error"):
        out.error = str(e["error"])
    if e.get("job"):
        out.job.id = f"job_{e['job']}"
    if e.get("tapped"):
        out.tapped = str(e["tapped"])
    if e.get("asked_on"):
        out.asked_on.id = f"dev_{e['asked_on']}"
    if isinstance(e.get("pane"), dict):
        out.pane.open, out.pane.at = str(e["pane"].get("open") or ""), str(e["pane"].get("at") or "")
    if e.get("text"):
        out.text = str(e["text"])
    if e.get("cancelled"):       # a form card's or a verb's, by whoever ran it (MB-1190): still STATE_FAILED
        out.cancelled = True
    if e.get("expired"):
        out.expired = True
    if e.get("sign_in"):
        out.sign_in.id = f"sgn_{e['sign_in']}"
    if e.get("label"):
        out.label = str(e["label"])
    if e.get("form"):
        out.form = str(e["form"])
    return out


def ask_of(kind: str, q, by_handle) -> blocks_pb2.Ask:
    if kind == "choice" and q.decision:
        return decision_ask(q.decision, by_handle)
    if kind == "question" and q.question:
        return question_ask(q.question, refs_pb2.MemberRef(id=q.author.id), by_handle)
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
                decides=[refs_pb2.MemberRef(id=m) for m in d.for_],
                choice=B.Ask.Choice(options=d.options, **({"pick": d.pick} if d.pick else {})))
    if (m := member_of(by_handle, d.asker)) is not None:
        out.asker.CopyFrom(m)
    if d.sign_in:
        out.choice.sign_in.extension.id = d.sign_in.extension
        if d.sign_in.machine:
            out.choice.sign_in.machine.name = d.sign_in.machine
    if d.answer:
        a = answered(out, by_handle, d.answer.by)
        a.text = d.answer.text
        if d.answer.at:
            a.at.CopyFrom(convert.stamp(d.answer.at))
        if d.answer.choice is not None:
            a.choice = d.answer.choice
        if d.answer.post:
            a.post.id = d.answer.post
        a.how = HOW.get(d.answer.how, B.Ask.Answer.HOW_UNSPECIFIED)
    return out


def question_ask(qq, author: refs_pb2.MemberRef, by_handle) -> blocks_pb2.Ask:
    """/v1's QuestionOut (a pane waiting on an answer) as an Ask: asked by the post's agent, with what answering it
    names (its id, machine and pane); its answer the option chosen, from 1, with its label."""
    out = B.Ask(state=QUESTION.get(qq.state, B.Ask.STATE_UNSPECIFIED), asker=author, question=B.Ask.Question(
        text=qq.text, options=[B.Ask.Question.Option(key=o.key, label=o.label) for o in qq.options],
        id=qq.id, kind=QUESTION_KINDS.get(qq.kind, B.Ask.Question.KIND_UNSPECIFIED)))
    if qq.machine:
        out.question.machine.name = qq.machine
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
        rule=pp.rule, list=pp.list, machine=refs_pb2.MachineRef(name=pp.machine), why=pp.why,
        id=pp.id, file=pp.file))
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
    for f in sr.get("fields") or []:     # the values it asked for by name (MB-926): the form's first rows
        field = out.secret.fields.add(name=f["name"], plain=f.get("plain") is True, optional=f.get("optional") is True)
        if f.get("title"):
            field.title = f["title"]
    if sr.get("title"):
        out.secret.title = sr["title"]
    if (m := member_of(by_handle, sr.get("by"))) is not None:
        out.asker.CopyFrom(m)
    if sr.get("stored_by"):
        answered(out, by_handle, sr["stored_by"])
    return out


def spawn_pb(sp, by_handle, lives: dict[int, str] | None = None) -> blocks_pb2.Spawn:
    """/v1's SpawnOut as a Spawn card: one waiting on its setup is in STATE_SETUP, its note saying for whom. A READY
    one carries its agent's live state from `lives` (spawn_live.py, by member id)."""
    if sp is None:
        return B.Spawn()
    out = B.Spawn(state=SPAWN.get(sp.status, B.Spawn.STATE_UNSPECIFIED))
    if (m := member_of(by_handle, sp.handle)) is not None:
        out.agent.CopyFrom(m)
        if out.state == B.Spawn.STATE_READY and (live := (lives or {}).get(convert.number(m.id))):
            out.live = LIVE[live]
    if sp.machine:
        out.machine.name = sp.machine
    for name, value in (("harness", sp.type), ("label", sp.label), ("folder", sp.dir), ("task", sp.task),
                        ("note", sp.note)):
        if value is not None:
            setattr(out, name, value)
    return out




# ---------------------------------------------------------------- every post is its rows (TYPES-12)


def composed(r, meta: dict, attached, card: str | None, shown, shown_as: str | None = None
             ) -> tuple[list[blocks_pb2.Block], list[str]]:
    """A post's blocks in the order the apps draw them, and what they are (words, chart, decision, …): from its
    messages row `r` (kind, body), its records in `meta` (an extension's answer, a spawn card, its decision and secret
    request), its files (`attached`: asset_id, version_id), the card a table keeps for it (`card`: question or
    permission) and its display blocks (`shown`: a chart, its own, or an extension's answer, `shown_as` saying which).
    A question, permission or /spawn card is its drawn block alone: the apps draw that card without the words, which
    its writers keep in the body. An extension's words go first only when its answer's text blocks don't say them."""
    from ..server.v1.conversations import spawn_out

    shown, out, parts = list(shown), [], []
    body = (r["body"] or "").strip()
    if r["kind"] == "spawn" and spawn_out(meta) is not None:
        card = "spawn"
    elif r["kind"] not in ("question", "permission"):
        card = None
    if card is not None:
        out.append(marker(card))
        parts.append(card)
    elif isinstance(meta.get("extension"), dict):
        said = {"\n\n".join(b.text.markdown for b in shown
                            if b.WhichOneof("family") == "text" and not b.text.HasField("heading")).strip(),
                words(shown)}
        if body and body not in said:   # the words agents read, when its text blocks don't say them
            out.append(B.Block(text=B.Text(markdown=body)))
            parts.append("words")
        out.extend(shown)
        out.append(marker("extension_answer"))   # running, done or failed, and who tapped: its record's
        parts.append("extension answer")
    else:
        if body:
            out.append(B.Block(text=B.Text(markdown=body)))
            parts.append("words")
        out.extend(shown)
        if shown and shown_as:
            parts.append(shown_as)
    if card is None and meta.get("decision"):
        out.append(marker("choice"))
        parts.append("decision")
    if card is None and meta.get("secret_request"):
        out.append(marker("secret"))
        parts.append("secret request")
    if attached:
        out.append(files_block(attached))
        parts.append("files")
    return out, parts


def post_row(c, mid: int):
    r = c.execute("SELECT id, kind, body, meta FROM messages WHERE id = ?", (mid,)).fetchone()
    meta = core_db.loads(r["meta"], {})
    attached = c.execute("SELECT asset_id, version_id FROM message_attachments WHERE message_id = ? ORDER BY position",
                         (mid,)).fetchall()
    return r, meta if isinstance(meta, dict) else {}, attached


def own_files(b: blocks_pb2.Block) -> bool:
    """A post's own files block, its attachments: a files block without a name (a display block's image has one)."""
    return b.WhichOneof("family") == "files" and not b.HasField("name")


def made(c, mid: int, shown=(), given=None) -> None:
    """A new post's rows, in the transaction that makes it (board.post): `given`, a typed post's own blocks (checked),
    with a files block for any file its words link and its blocks don't name; else made from the post as it is
    (composed), with `shown` its display blocks. A card a record makes after the post adds its own (carded)."""
    r, meta, attached = post_row(c, mid)
    if given is None:
        blocks, _ = composed(r, meta, attached, None, shown)
    else:
        blocks = [B.Block.FromString(b.SerializeToString()) for b in given]
        named = {convert.number(f.file.id) for b, _ in walk(blocks) if b.WhichOneof("family") == "files"
                 for f in b.files.files}
        if linked := [a for a in attached if a["asset_id"] not in named]:
            blocks.append(files_block(linked))
    if blocks:
        write(c, mid, blocks)


def carded(c, mid: int, kind: str) -> None:
    """The card a record makes after its post (a decision, a secret request, a question or a permission request) as
    its row, in its place: before the post's files, or for a question or permission request in place of its words
    (its card says them). Once: a post that has it already is left as it is."""
    blocks = read(c, [mid]).get(mid, [])
    if any(drawn(b) == kind for b, _ in walk(blocks)):
        return
    if kind in CARD_WORDS:
        blocks = [marker(kind), *(b for b in blocks if own_files(b))]
    else:
        at = next((i for i, b in enumerate(blocks) if own_files(b)), len(blocks))
        blocks.insert(at, marker(kind))
    write(c, mid, blocks)


def rewrite(c, mid: int, shown) -> None:
    """A post's rows after core changed it (a chart redrawn, an extension's answer, a sync's new files), inside the
    caller's write transaction, which reads them: made again as a new post's are (composed), with `shown` its display
    blocks now. Each keeps its row's id where it's the same block: a drawn card by its record, its files block, and
    its words and display blocks by place and family. It isn't a person's edit: no edited time, audit or mentions."""
    r, meta, attached = post_row(c, mid)
    card = "question" if c.execute("SELECT 1 FROM questions WHERE message_id = ?", (mid,)).fetchone() else \
        "permission" if c.execute("SELECT 1 FROM permission_requests WHERE message_id = ?", (mid,)).fetchone() else None
    new, _ = composed(r, meta, attached, card, shown)
    old = read(c, [mid]).get(mid, [])
    used = {b.id for b, _ in walk(new) if b.id}

    def slot(b) -> str | None:
        return drawn(b) or ("files" if own_files(b) else None)

    spare = {}
    for b in old:
        if slot(b) is not None:
            spare.setdefault(slot(b), b)
    for o, n in zip([b for b in old if slot(b) is None], [b for b in new if slot(b) is None]):
        if not n.id and o.WhichOneof("family") == n.WhichOneof("family") and o.id not in used:
            n.id = o.id
            used.add(o.id)
    for n in new:
        if slot(n) in spare and not n.id and spare[slot(n)].id not in used:
            n.id = spare.pop(slot(n)).id
            used.add(n.id)
    write(c, mid, new)


def displayed(c, dicts) -> list[blocks_pb2.Block]:
    """Display blocks as /v1 has them (post_blocks.check's, a chart's {type: chart, spec}) as their families
    (typed/blocks.py's block_pb, Custom where they don't fit), the members they name looked up."""
    named = typed_blocks.handles(list(dicts))
    by = convert.members_by_handle(c, named)
    who = {h: convert.member(by[h.lstrip("@").lower()]) for h in named if h.lstrip("@").lower() in by}
    return [block_pb(d, who) for d in dicts]


def chart_of(shown) -> tuple[int, dict | None]:
    """Where a post's chart is among its display blocks, and its spec (chart/v1, as checked)."""
    for i, b in enumerate(shown):
        try:
            d = block_dict(b)
        except (NoHome, KeyError):
            continue
        if d.get("type") == "chart" and isinstance(d.get("spec"), dict):
            return i, d["spec"]
    return -1, None


def shown_of(c, mid: int) -> list[blocks_pb2.Block]:
    """A post's display blocks as its rows keep them, with their ids: not its words, cards or files."""
    blocks = read(c, [mid]).get(mid, [])
    r = c.execute("SELECT body FROM messages WHERE id = ?", (mid,)).fetchone()
    if blocks and blocks[0].WhichOneof("family") == "text" and not blocks[0].text.HasField("heading") and \
            blocks[0].text.markdown.strip() == (r["body"] or "").strip():
        blocks = blocks[1:]   # its words
    return [b for b in blocks if not drawn(b) and not own_files(b)]


def shown_today(c, rows) -> dict[int, list[dict]]:
    """Posts' display blocks (shown_of's) as today's block dicts, by post (messages rows: id, body)."""
    mids = [r["id"] for r in rows]
    blocks = read(c, mids)
    named = {i.who.id for bs in blocks.values() for b, _ in walk(bs) if b.WhichOneof("family") == "list"
             for i in b.list.items if i.HasField("who")}   # a list item's avatar, a timeline event's who
    ids = sorted(convert.number(m) for m in named if m)
    handles = {f"mem_{r[0]}": r[1] for r in c.execute(
        f"SELECT id, handle FROM members WHERE id IN ({','.join('?' * len(ids))})", ids)} if ids else {}
    out = {}
    for r in rows:
        bs = blocks.get(r["id"], [])
        if bs and bs[0].WhichOneof("family") == "text" and not bs[0].text.HasField("heading") and \
                bs[0].text.markdown.strip() == (r["body"] or "").strip():
            bs = bs[1:]
        dicts = []
        for b in bs:
            if drawn(b) or own_files(b):
                continue
            try:
                dicts.append(block_dict(b, handles))
            except (NoHome, KeyError):
                dicts.append({"type": b.WhichOneof("family")})
        out[r["id"]] = dicts
    return out


def buttons(c, mid: int) -> list[dict]:
    """An extension's answer's buttons, in order: each actions block's, kept whole (Custom) as the answer gave them."""
    return [x for b, _ in walk(read(c, [mid]).get(mid, []))
            if b.WhichOneof("family") == "custom" and b.custom.type == "actions"
            for x in block_dict(b).get("buttons") or []]


def reworded(c, mid: int, text: str) -> None:
    """A words edit from outside the blocks (board.edit: /v1's and /api's edits): its words block takes the new
    words, its other blocks stay as they are, and a post with none gets one, first. A post whose words are in several
    blocks changes through them."""
    blocks = read(c, [mid]).get(mid, [])
    said = word_blocks(blocks)
    if len(said) > 1:
        raise board.BoardError(f"this post's words are in {len(said)} blocks: change them with UpdatePost or "
                               "UpdateBlock")
    if said:
        said[0][0].text.markdown = text.strip()
    else:
        blocks.insert(0, B.Block(text=B.Text(markdown=text.strip())))
    write(c, mid, blocks)


def renamed(c, mention, new: str, like: str) -> None:
    """A member renamed: @old becomes @new in every text block's words, as board.rename does in the posts' bodies
    (`mention` finds @old, `like` is its LIKE pattern)."""
    for r in c.execute(f"SELECT id, body FROM post_blocks WHERE family = 'text' AND {core_db.contains('body')}",
                       (like,)).fetchall():
        block = core_db.loads(r["body"], {})
        text = block.get("text") or {}
        written = mention.sub(f"@{new}", text.get("markdown") or "")
        if written != (text.get("markdown") or ""):
            text["markdown"] = written
            c.execute("UPDATE post_blocks SET body = ? WHERE id = ?", (core_db.dumps(block), r["id"]))


def unfiled(c, asset_id: int) -> None:
    """A file deleted: it goes from every post's files blocks, as from their attachments, and a block left with none
    goes too."""
    name = f"file_{asset_id}"
    for r in c.execute(f"SELECT id, body FROM post_blocks WHERE family = 'files' AND {core_db.contains('body')}",
                       (f'%"{core_db.like_escape(name)}"%',)).fetchall():
        b = json_format.ParseDict(json.loads(r["body"]), B.Block())
        kept = [f for f in b.files.files if f.file.id != name]
        if len(kept) == len(b.files.files):
            continue
        if kept:
            del b.files.files[:]
            b.files.files.extend(kept)
            c.execute("UPDATE post_blocks SET body = ? WHERE id = ?", (stored(b), r["id"]))
        else:
            c.execute("DELETE FROM post_blocks WHERE id = ?", (r["id"],))
