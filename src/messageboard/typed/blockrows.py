"""A post's blocks as rows (TYPES-13, docs/dev/types.md). post_blocks keeps each block with its id from the table's
own sequence, so a block keeps its id through edits and moves; a layout's children (each tab's) and a custom block's
fallback are rows under it, each with its own id.

A post holds what a /v1 post may: its words (text blocks), its files (files blocks, each one the author can see,
attached as /v1 attaches them), the display blocks /v1's post_blocks.check takes, checked by that same check, and a
decision (an Ask block with a choice, checked as post_message's options are; its row keeps the choice, and the rest
is the post's decision, read back into it). Its body is its words, every text block's that isn't a heading, in order:
what search, notifications and agents read until the switch. A post made through /v1 has no rows. One with only words
and files moves in on its first change here; any other is changed through /v1 until the switch moves every post in."""

from __future__ import annotations

import json
from collections import defaultdict

from google.protobuf import json_format

from pointman.v1 import blocks_pb2, ids_pb2

from ..server import board, decisions, post_blocks
from ..server import db as core_db
from ..server.v1 import conversations as v1_conv
from ..server.v1.common import ApiError, not_found
from ..server.v1.files import file_row
from . import convert
from .blocks import NoHome, block_dict
from .routes import Call

B = blocks_pb2
MAX_FILES = 12   # a /v1 post's (PostBody.files)
NOT_HERE = {"spawn": "a /spawn card is core's: post `/spawn …` as your words"}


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
    """A post's decision: its Ask block's options and pick, checked as post_message's are (decisions.check), or None.
    One a post, and only a choice; the rest of an Ask (its state, who asked and decides, the answer) is core's."""
    found = [(b, where) for b, where in walk(blocks) if b.WhichOneof("family") == "ask"]
    if not found:
        return None
    if len(found) > 1:
        raise ApiError(422, "invalid_request", f"{found[1][1]}: a post asks one decision")
    b, where = found[0]
    if b.ask.WhichOneof("kind") != "choice":
        raise ApiError(422, "invalid_request", f"{where}: a decision is an Ask with a choice: 2 to "
                                               f"{decisions.MAX_OPTIONS} options, and your pick")
    try:
        return decisions.check(list(b.ask.choice.options), b.ask.choice.pick if b.ask.choice.HasField("pick") else None)
    except board.BoardError as e:
        raise ApiError(422, "invalid_request", f"{where}.ask.choice: {e}") from None


def check(x: Call, blocks) -> tuple[str, list[tuple[int, int | None]]]:
    """A post's blocks checked as a /v1 post's are: its words, and its files as attachments (asset, pinned version),
    or a 422 saying where and what's wrong."""
    if not blocks:
        raise ApiError(422, "invalid_request", "blocks: a post is at least one block")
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
        if family in NOT_HERE:
            raise ApiError(422, "invalid_request", f"{where}: {NOT_HERE[family]}")
        if family == "files":   # attachments, checked below; what today's check sees is a stand-in
            files.extend((f, f"{where}.files.files[{j}]") for j, f in enumerate(b.files.files))
            b.empty.CopyFrom(B.Empty(title="files"))
        if family == "ask":     # the post's decision, checked by asked(); a stand-in too
            b.empty.CopyFrom(B.Empty(title="decision"))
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
    if not text and any(b.WhichOneof("family") not in ("files", "text") for b, _ in walk(blocks)):
        raise ApiError(422, "invalid_request", "blocks: a post with other blocks needs words too: a text block of "
                                               "a line or two saying what they show, which notifications, search and "
                                               "agents read")
    if not text and not files:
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
    """A block as its row keeps it: protobuf JSON, its id and its children left out, and of an Ask only its choice
    (the rest is the post's decision, until the switch)."""
    kept = B.Block()
    kept.CopyFrom(b)
    kept.ClearField("id")
    if kept.WhichOneof("family") == "ask":
        kept.ask.CopyFrom(B.Ask(choice=kept.ask.choice))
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
        return mid, rows, set()
    if q.kind != "message" or q.blocks or q.chart or q.decision or q.secret_request or q.extension:
        raise ApiError(409, "conflict", "this post was made through /v1 with more than words and files: change it "
                                        "there until the switch moves its blocks in (TYPES-13)")
    out = [B.Block(id=placeholder(mid, 1), text=B.Text(markdown=q.text))] if q.text else []
    attached = x.c.execute("SELECT asset_id, version_id FROM message_attachments WHERE message_id = ? ORDER BY position",
                           (mid,)).fetchall()
    if attached:
        refs = [B.Files.FileRef(file=ids_pb2.FileId(value=f"file_{a['asset_id']}")) for a in attached]
        for ref, a in zip(refs, attached):
            if a["version_id"] is not None:
                ref.version.value = f"ver_{a['version_id']}"
        out.append(B.Block(id=placeholder(mid, 2), files=B.Files(files=refs)))
    return mid, out, {b.id.value for b in out}


def change(x: Call, post: str, edit) -> None:
    """One change to a post of yours: its blocks read, changed by `edit(blocks, placeholders) -> blocks` and saved, in
    one write transaction. Those run one at a time (db.transaction's writer lock), so two changes at once can't lose
    either (cairn, 5918 [19877])."""
    with core_db.transaction(x.c):
        mid, blocks, placeholders = current(x, post)
        save(x, mid, edit(blocks, placeholders), placeholders)


def save(x: Call, mid: int, blocks, placeholders: set[str] = frozenset()) -> None:
    """A post's blocks, changed, inside change()'s transaction: checked as a new post's are, its words through
    board.edit (its mentions, references, audit and edited time follow them), its files attached afresh and its rows
    rewritten. The `placeholders` given back are new rows. Its decision stays as it was asked: its Ask block can move,
    not change, come or go."""
    for b, _ in walk(blocks):
        if b.id.value in placeholders:
            b.ClearField("id")
    text, attachments = check(x, blocks)
    had = (core_db.loads(board.message(x.c, mid)["meta"], {}) or {}).get("decision")
    if asked(blocks) != ((had["options"], had.get("pick")) if had else None):
        raise ApiError(422, "invalid_request", "blocks: a post's decision is asked when it's posted, and stays: send its "
                                               "Ask block back as it is (SettleDecision settles it)")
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
