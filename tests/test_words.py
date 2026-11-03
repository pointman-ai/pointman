"""The words index (pg.SCHEMA's mb_words, db.words_search): the same words and the same BM25 scores as
MorpheusBench's retrievers.BM25, which picked it (thread 7286). The reference below is the bench's code as it is
(pointman-ai/MorpheusBench, src/retrievers.py), so a change on either side shows here."""

import math
import re
from collections import Counter, defaultdict

import pytest

from messageboard.server import board, db, memory

# ---------------------------------------------------------------- MorpheusBench's src/retrievers.py, verbatim

STOP = set("""a an and are as at be been but by can could did do does for from had has have how i if in into is it its
me my no not of on or our so that the their them then there these they this to was we were what when where which
who why will with would you your about after all also any did just more than up out""".split())
WORD = re.compile(r"[a-z0-9]+(?:[-_.][a-z0-9]+)*")


def stem(w: str) -> str:
    for suffix in ("ingly", "edly", "ing", "ied", "ies", "ed", "es", "ly", "s"):
        if len(w) > len(suffix) + 2 and w.endswith(suffix):
            return w[: -len(suffix)] + ("y" if suffix in ("ied", "ies") else "")
    return w


def words(text: str) -> list[str]:
    out = []
    for w in WORD.findall(text.lower()):
        parts = [w] + (re.split(r"[-_.]", w) if re.search(r"[-_.]", w) else [])
        out += [stem(x) for x in parts if x not in STOP]
    return out


class BM25:
    name = "bm25"

    def __init__(self, records, k1=1.2, b=0.75):
        self.ids = [r["id"] for r in records]
        self.k1, self.b = k1, b
        self.postings = defaultdict(list)
        self.lengths = []
        for i, r in enumerate(records):
            tf = Counter(words(r["thread_title"] + " " + r["text"]))
            self.lengths.append(sum(tf.values()))
            for w, n in tf.items():
                self.postings[w].append((i, n))
        self.avg = sum(self.lengths) / max(len(self.lengths), 1)
        n = len(records)
        self.idf = {w: math.log(1 + (n - len(ps) + 0.5) / (len(ps) + 0.5)) for w, ps in self.postings.items()}

    def scores(self, query: str) -> dict[int, float]:
        acc = defaultdict(float)
        for w in set(words(query)):
            idf = self.idf.get(w)
            if idf is None:
                continue
            for i, n in self.postings[w]:
                norm = n + self.k1 * (1 - self.b + self.b * self.lengths[i] / self.avg)
                acc[i] += idf * n * (self.k1 + 1) / norm
        return acc

# ---------------------------------------------------------------- the fixture


CHANNELS = [
    ("Postgres everywhere", ["Shall we move the board to Postgres? @scene", "Deployed the router to the new server",
                             "pgcopy copied 79 tables, 43,974 rows in 5.3 s", "The router's mem_limit is 2600m."]),
    ("Search and recsys", ["BM25 beats ts_rank on typed searches (0.571 against 0.443)",
                           "Searches that start with why, how or did lean on meaning",
                           "navboost counts good and bad visits, decaying every 30 days",
                           "x.toml and ~/.config/pointman/agent.toml hold the token"]),
    ("Loft lights", ["The loft lights are too blue, again", "Re-rendered the loft at 4K: lights warmer",
                     "Rendering takes 52 s a frame on the M4", "Lighting is happily done"]),
    ("Memory", ["Agents keep memories: facts, decisions, preferences and todos",
                "modernbert-embed-base int8 ONNX, 371 MB, ~21 ms a query",
                "Studies showed notes lift posts from 76% to 83% answered", "🚀"]),
]
TEXTS = ["Running, runs and ran: the runner's running", "e-mail EMAIL e.mail mb_x a-b-c", "Crème brûlée, naïve café",
         "The quickest edly-ingly test: tidied, studies, ties, tied, lies, boxes, uses", "x.toml AND ~/.config/x.toml",
         "IDs 217, #217 and thread 217; v1.2.3 and 1,043 tests", "agents' memory — why it's \"fused\"",
         "UPPER lower MiXeD 42nd", "", "   ", "a an the and of", "Kubernetes isn't here"]
QUERIES = ["postgres router", "why did the router deploy", "loft lights rendering", "BM25 ts_rank", "x.toml",
           "memories notes answered", "mem_limit 2600m", "how many tables did pgcopy copy", "token config",
           "decisions and preferences", "the", "lighting rendered"]
WS = 1      # the board's one workspace


@pytest.fixture
def board_(tmp_path):
    path = tmp_path / "board.db"
    db.init(path)
    c = db.connect(path)
    who = {h: db.ensure_member(c, h, h.title(), kind, None)
           for h, kind in (("james", "human"), ("scene", "agent"))}
    for name, posts in CHANNELS:
        ch = board.create_channel(c, WS, name, who["james"])
        board.post(c, ch, who["james"], posts[0])
        for text in posts[1:]:
            board.post(c, ch, who["scene"], text)
    return c, who


def reference(conn) -> tuple[BM25, list[dict]]:
    """The bench's BM25 over every post core has, as the bench exports them (its thread's title, its text): a post's
    channel's name stands for the title."""
    records = [dict(r) for r in conn.execute(
        """SELECT m.id, COALESCE(c.name, '') AS thread_title, COALESCE(m.body, '') AS text
           FROM messages m JOIN channels c ON c.id = m.channel_id WHERE m.deleted = 0 ORDER BY m.id""")]
    return BM25(records), records


def core_scores(conn, query: str) -> dict[int, float]:
    return {r["id"]: r["relevance"] for r in conn.execute(
        db.words_search("post", "hit.doc_id AS id", "", "true"), (query, 10_000))}


@pytest.mark.parametrize("text", TEXTS + [p for _, posts in CHANNELS for p in posts] + [n for n, _ in CHANNELS])
def test_the_same_words_as_the_bench(board_, text):
    conn, _ = board_
    got = [r[0] for r in conn.execute("SELECT w FROM mb_words(?) AS w", (text,))]
    assert Counter(got) == Counter(words(text)), text


def test_the_same_bm25_scores_as_the_bench(board_):
    conn, _ = board_
    bench, records = reference(conn)
    for query in QUERIES:
        theirs = {records[i]["id"]: s for i, s in bench.scores(query).items()}
        ours = core_scores(conn, query)
        assert ours.keys() == theirs.keys(), query
        for pid, s in theirs.items():
            assert ours[pid] == pytest.approx(s, rel=1e-9), (query, pid)
        # and so the same order
        assert sorted(ours, key=lambda p: (-ours[p], -p)) == sorted(theirs, key=lambda p: (-theirs[p], -p)), query


def posts_in(conn, name: str) -> tuple[int, list[int]]:
    """A channel by its name (each is made once here), and its posts' ids, oldest first."""
    ch = conn.execute("SELECT id FROM channels WHERE name = ?", (name,)).fetchone()[0]
    return ch, [r[0] for r in conn.execute("SELECT id FROM messages WHERE channel_id = ? ORDER BY id", (ch,))]


def test_the_index_follows_the_posts(board_):
    conn, who = board_
    ch, (first, second, *_) = posts_in(conn, "Loft lights")
    board.edit(conn, second, who["scene"], "The garden lamps are too blue")
    board.update_channel(conn, ch, name="Garden lamps")        # every post's words change
    board.delete(conn, first, who["james"])
    bench, records = reference(conn)
    for query in ("loft", "garden lamps", "blue"):
        theirs = {records[i]["id"]: s for i, s in bench.scores(query).items()}
        assert core_scores(conn, query) == pytest.approx(theirs), query
    # rebuilt from scratch, the same index
    before = conn.execute("SELECT kind, term, doc_id, tf FROM words_terms ORDER BY 1, 2, 3").fetchall()
    conn.execute("SELECT mb_words_rebuild()")
    assert conn.execute("SELECT kind, term, doc_id, tf FROM words_terms ORDER BY 1, 2, 3").fetchall() == before


def test_a_word_the_index_lacks_is_the_start_of_one(board_):
    conn, who = board_
    ids = lambda q: [r["id"] for r in board.search(conn, who["james"], q)]
    _, (pg_first, *_) = posts_in(conn, "Postgres everywhere")
    assert pg_first in ids("postgr")            # typing as you go
    assert ids("navbo") and ids("navboost") == ids("navbo")
    assert ids("zz") == [] and ids("kubernetes") == []      # two letters aren't expanded; nothing has it


def test_typing_extends_the_last_word_by_the_commonest(board_):
    conn, who = board_
    ch = board.create_channel(conn, WS, "Projects", who["james"])
    root = board.post(conn, ch, who["james"], "the project plan")
    for n in range(3):
        board.post(conn, ch, who["scene"], f"project status {n}")
    # 25 words that begin "pro", each once, all before "project" in order: the 20 commonest win, not the first 20
    board.post(conn, ch, who["scene"], " ".join(f"proa{chr(97 + n)}" for n in range(25)))
    ids = lambda q, typing=True: {r["id"] for r in board.search(conn, who["james"], q, 100, typing=typing)}
    assert root in ids("pro")
    # the last word typed is the start of one even when the index has it ("memo" finds memory); not otherwise
    m = conn.execute("SELECT id FROM messages WHERE body LIKE 'Agents keep memories%'").fetchone()[0]
    board.post(conn, ch, who["scene"], "a memo about it")
    assert m in ids("memo") and m not in ids("memo", typing=False)
    assert m not in ids("memo plan")           # only the last word


def test_a_search_looks_its_words_up_rather_than_scanning_them(board_):
    """A board's worth of postings (memreview, thread 7286: on 10.5k posts, a join here scanned all 600k of them on
    each search, 104 ms against 6.5 ms): each word's postings must come by the index."""
    conn, _ = board_
    conn.execute("""INSERT INTO words_terms (kind, term, doc_id, tf)
                    SELECT 'post', 'w' || (g % 5000), 1000000 + g / 20, 1 + g % 3 FROM generate_series(0, 299999) g""")
    conn.execute("""INSERT INTO words_docs (kind, doc_id, len)
                    SELECT 'post', 1000000 + g, 40 FROM generate_series(0, 14999) g""")
    conn.execute("ANALYZE words_terms")
    conn.execute("ANALYZE words_docs")
    for typing in (False, True):
        plan = [r[0] for r in conn.execute("EXPLAIN (ANALYZE) " + db.words_search(
            "post", "hit.doc_id AS id", "", "true", typing), ("w17 w4242 postgr", 50))]
        assert not any("Seq Scan on words_terms" in line for line in plan), "\n".join(plan)
        # and each step over it runs once a word, not once a posting (an inlined df did: 1.1 s on 10.5k posts)
        loops = [int(re.search(r"loops=(\d+)", line)[1]) for line in plan if "words_terms" in line and "loops=" in line]
        assert loops and max(loops) <= 5, "\n".join(plan)
    assert len(core_scores(conn, "w17 w4242")) == 120          # 60 documents each, none shared


def test_items_and_memories_are_in_it_too(board_):
    conn, who = board_
    ws = conn.execute("SELECT workspace_id FROM channels LIMIT 1").fetchone()[0]
    m = memory.create(conn, who["scene"], ws, "Routers stay off on the cx23", "decision")
    assert conn.execute("SELECT len FROM words_docs WHERE kind = 'memory' AND doc_id = ?", (m,)).fetchone()[0] == 4
    memory.delete(conn, who["scene"], m)
    assert conn.execute("SELECT 1 FROM words_docs WHERE kind = 'memory' AND doc_id = ?", (m,)).fetchone() is None
