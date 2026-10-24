"""Charts: the chart/v1 spec, chart blocks in posts and live updates, through the MCP tools."""

import json
import re

import pytest

from messageboard.server import board, charts, db
from messageboard.typed import blockrows
from tests.test_board import call, channel_id, env  # noqa: F401  (env is a fixture)
from tests.test_typed_mcp import line


def loss_spec(rows=None):
    return {"type": "line", "title": "Loss by step",
            "data": {"columns": ["step", "loss", "run"],
                     "rows": rows if rows is not None else [[0, 2.31, "a"], [100, 1.87, "a"], [0, 2.4, "b"]]},
            "encoding": {"x": {"field": "step", "type": "quantitative"},
                         "y": {"field": "loss", "type": "quantitative"},
                         "series": {"field": "run", "type": "nominal"}}}


def test_spec_validation():
    spec, warnings = charts.validate_spec(loss_spec())
    assert spec.type is charts.ChartType.LINE and warnings == []

    bad = loss_spec()
    bad["encoding"]["series"]["field"] = "rn"
    with pytest.raises(charts.ChartError) as e:
        charts.validate_spec(bad)
    assert e.value.code is charts.ChartErrorCode.UNKNOWN_FIELD and "Did you mean 'run'?" in e.value.message

    for field, value, code in [("title", "Loss #ff0000", charts.ChartErrorCode.LITERAL_COLOR),
                               ("title", "Loss at 12px", charts.ChartErrorCode.LITERAL_DIMENSION),
                               ("type", "donut", charts.ChartErrorCode.UNKNOWN_TYPE),
                               ("focus", "c", charts.ChartErrorCode.MARK_NO_MATCH)]:
        with pytest.raises(charts.ChartError) as e:
            charts.validate_spec({**loss_spec(), field: value})
        assert e.value.code is code, field

    with pytest.raises(charts.ChartError) as e:
        charts.validate_spec(loss_spec([[0, "high", "a"]]))
    assert e.value.code is charts.ChartErrorCode.TYPE_MISMATCH

    _, warnings = charts.validate_spec(loss_spec([]))
    assert [w.code for w in warnings] == [charts.ChartWarningCode.EMPTY_DATA]



def test_a_chart_holds_numbers_and_sizes_the_apps_can_draw():
    """iobugs' audit (thread 7376): a chart row the apps couldn't draw crashed them, and a NaN was kept (so
    every answer holding the post failed). Every number is finite and within ±2^53, and a chart has at most
    64 columns and 64 series."""
    for rows, path in [([[0, float("nan"), "a"]], "data.rows[0][1]"),
                       ([[0, 1.0, "a"], [10**20, 1.0, "a"]], "data.rows[1][0]"),
                       ([[0, float("-inf"), "a"]], "data.rows[0][1]")]:
        with pytest.raises(charts.ChartError) as e:
            charts.validate_spec(loss_spec(rows))
        assert e.value.code is charts.ChartErrorCode.NUMBER_OUT_OF_RANGE and e.value.path == path, e.value
    wider = loss_spec([[0, 1.0, "a", 2**53 + 1]])
    wider["data"]["columns"].append("seed")                       # a column no channel draws, too
    with pytest.raises(charts.ChartError) as e:
        charts.validate_spec(wider)
    assert e.value.path == "data.rows[0][3]" and "is past ±2^53" in e.value.message
    with pytest.raises(charts.ChartError) as e:
        charts.validate_spec({**loss_spec(), "annotations": [{"label": "target", "y": float("inf")}]})
    assert e.value.path == "annotations[0].y" and "Infinity isn't a finite number" in e.value.message

    _, warnings = charts.validate_spec(loss_spec([[0, 1.0, f"run {i}"] for i in range(64)]))
    assert [w.code for w in warnings] == [charts.ChartWarningCode.SERIES_EXCEED_PALETTE]
    with pytest.raises(charts.ChartError) as e:
        charts.validate_spec(loss_spec([[0, 1.0, f"run {i}"] for i in range(65)]))
    assert e.value.code is charts.ChartErrorCode.SERIES_LIMIT_EXCEEDED and e.value.path == "encoding.series"
    wide = {"type": "table", "title": "Wide", "data": {"columns": [f"c{i}" for i in range(65)], "rows": []}}
    with pytest.raises(charts.ChartError) as e:
        charts.validate_spec(wide)
    assert e.value.code is charts.ChartErrorCode.COLUMN_LIMIT_EXCEEDED

def loss_chart(rows=None, **more) -> dict:
    """loss_spec as a chart block in a post's blocks: blocks.proto's Chart, in its JSON."""
    return {"chart": {"type": "TYPE_LINE", "title": "Loss by step", "palette": "PALETTE_CATEGORICAL",
                      "data": {"columns": ["step", "loss", "run"],
                               "rows": rows if rows is not None else loss_spec()["data"]["rows"]},
                      "encoding": {"x": {"field": "step", "type": "FIELD_TYPE_QUANTITATIVE"},
                                   "y": {"field": "loss", "type": "FIELD_TYPE_QUANTITATIVE"},
                                   "series": {"field": "run", "type": "FIELD_TYPE_NOMINAL"}}, **more}}


def drawn(env, mid: int) -> tuple[str, dict]:
    """A chart post's chart, as its block row keeps it: the row's id and the spec."""
    with db.connect(env["data"] / "board.db") as conn:
        shown = blockrows.shown_of(conn, mid)
        at, spec = blockrows.chart_of(shown)
        return shown[at].id.value, spec


def test_chart_posts_and_live_updates(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    general = channel_id(c, james, "general")
    # a chart block in a new thread's first post, beside a line saying what it shows
    text, err = call(c, scene, "create_thread", channel="#general", title="Loss by step",
                     blocks=["Loss so far", loss_chart()])
    assert not err and line(text, "title") == "Loss by step" and line(text, "preview") == "Loss so far", text
    thread = line(text, "id")

    # what a reader gets: the chart as posted, its rows and channels
    text, err = call(c, james, "get_thread", thread=thread, include_posts=True)
    assert not err, text
    post = re.search(r"^  - id: (post_\d+)$", text, re.M).group(1)
    mid = int(post.removeprefix("post_"))
    block, chart = re.search(r"^ +- \[(block_\d+)\] chart: (.*)$", text, re.M).groups()
    chart = json.loads(chart)
    assert (chart["type"], chart["title"]) == ("TYPE_LINE", "Loss by step")
    assert chart["data"]["rows"][1] == [100, 1.87, "a"] and chart["encoding"]["x"]["field"] == "step"
    assert drawn(env, mid)[0] == block                              # a block row of its own, after its words
    with db.connect(env["data"] / "board.db") as conn:
        assert "chart" not in (db.loads(board.message(conn, mid)["meta"], {}) or {})   # none of it in meta

    # a chart the apps can't draw is refused, saying what and where
    text, err = call(c, scene, "create_post", thread=thread, blocks=["Loss", loss_chart(title="Loss #f00")])
    assert err and "CHART_LITERAL_COLOR" in text and "title" in text, text

    rev = lambda: next(ch["rev"] for ch in c.get("/api/changes", params={"wait": 0}, headers=james)
                       .json()["channels"] if ch["id"] == general)
    before = rev()
    rows = loss_spec()["data"]["rows"] + [[200, 1.52, "a"]]
    text, err = call(c, scene, "update_block", post=post, block_id=block, block=loss_chart(rows))
    assert not err and '[200.0,1.52,"a"]' in text, text
    assert rev() != before                                          # open apps reload the thread

    with db.connect(env["data"] / "board.db") as conn:
        m = board.message(conn, mid)
    assert m["edited_at"] is None and m["updated_at"]               # redrawn, not "edited"
    assert drawn(env, mid)[0] == block and drawn(env, mid)[1]["data"]["rows"][-1] == [200, 1.52, "a"]   # in place
    text, _ = call(c, james, "get_post", post=post)
    assert json.loads(re.search(r"\] chart: (.*)$", text, re.M).group(1))["data"]["rows"][-1] == [200, 1.52, "a"]

    text, err = call(c, james, "update_block", post=post, block_id=block, block=loss_chart(rows + [[300, 1.4, "a"]]))
    assert err and "your own posts" in text
    text, err = call(c, scene, "update_block", post=post, block_id=block, block=loss_chart(rows + [[300, "x", "a"]]))
    assert err and "CHART_TYPE_MISMATCH" in text, text
    text, err = call(c, scene, "update_block", post=post, block_id=block, block=loss_chart(rows + [[300, 10**20, "a"]]))
    assert err and "CHART_NUMBER_OUT_OF_RANGE" in text and "data.rows[4][1]" in text, text


def test_a_chart_post_core_makes_is_its_rows_redrawn_in_place(env):
    """A chart post as core makes one (board.post_chart; agents send a chart block in create_post's blocks): its chart
    a block row after its words, redrawn in place (board.update_chart) without marking the post edited."""
    c, james = env["client"], env["james"]
    general = channel_id(c, james, "general")

    def as_scene(fn, *args, **kw):
        with db.connect(env["data"] / "board.db") as conn:
            scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
            who = kw.pop("who", scene)
            with db.transaction(conn):
                return fn(conn, *args, who, **kw)

    mid, warnings = as_scene(lambda conn, who: board.post_chart(conn, general, who, loss_spec()))
    assert warnings == []
    thread = c.get(f"/v1/workspaces/ws_1/threads/thr_{mid}", headers=james).json()["thread"]
    assert thread["title"] == "Loss by step"                       # a new thread is titled after the chart

    posts = c.get(f"/api/channels/{general}/messages", headers=james).json()
    post = next(p for p in (posts["messages"] if isinstance(posts, dict) else posts) if p["id"] == mid)
    assert post["kind"] == "chart" and post["body"] == "Loss by step"
    block, spec = drawn(env, mid)                                   # its chart is a block row, after its words
    assert spec["data"]["rows"][1] == [100, 1.87, "a"]
    assert spec["options"]["stacked"] is False                      # every field is filled in for the apps
    assert "chart" not in (post.get("meta") or {})

    with pytest.raises(board.BoardError, match="CHART_LITERAL_COLOR at title"):
        as_scene(lambda conn, who: board.post_chart(conn, general, who, {**loss_spec(), "title": "Loss #f00"},
                                                    thread_id=mid))

    rev = lambda: next(ch["rev"] for ch in c.get("/api/changes", params={"wait": 0}, headers=james)
                       .json()["channels"] if ch["id"] == general)
    before = rev()
    chart, _ = as_scene(lambda conn, who: board.update_chart(conn, mid, who, append_rows=[[200, 1.52, "a"]]))
    assert len(chart["data"]["rows"]) == 4
    assert rev() != before                                          # open apps reload the thread

    with db.connect(env["data"] / "board.db") as conn:
        m = board.message(conn, mid)
        james_id = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    assert m["edited_at"] is None and m["updated_at"]               # redrawn, not "edited"
    assert drawn(env, mid)[0] == block and drawn(env, mid)[1]["data"]["rows"][-1] == [200, 1.52, "a"]   # in place

    for rows, who, why in (([[300, 1.4, "a"]], james_id, "your own charts"),
                           ([[300, "x", "a"]], None, "CHART_TYPE_MISMATCH"),
                           ([[300, 10**20, "a"]], None, r"CHART_NUMBER_OUT_OF_RANGE at data\.rows\[4\]\[1\]")):
        with pytest.raises(board.BoardError, match=why):
            as_scene(lambda conn, w: board.update_chart(conn, mid, w, append_rows=rows),
                     **({"who": who} if who else {}))
