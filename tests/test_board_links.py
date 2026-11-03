"""Board links in the flatter board's shape, and the one-time rewrite of today's (board_links.py,
docs/dev/flatter-board.md "Links and refs"; MB-823)."""

from messageboard.server.board_links import Link, channel_link, parse, post_link, rewrite_board_links

# old thread 2800 (#board-eng); post 32206 in it with a side thread holding 32233; old DM channel 40 whose threads
# 30210 (the oldest) and 31000 merge into DM 30210, 31000's later post 31005 and 30210's 30215 now in their threads
MERGED = {30210: 30210, 31000: 30210}
THREAD_OF = {32233: 32206, 30215: 30210, 31005: 31000}
OLD_CHANNELS = {5: "board-eng", 12: "pm-wake"}
OLD_DMS = {40: 30210}


def rewrite(text: str) -> str:
    return rewrite_board_links(text, merged=MERGED, thread_of=THREAD_OF, old_channels=OLD_CHANNELS, old_dms=OLD_DMS)


def test_the_new_forms():
    assert channel_link(2800) == "pointman://channel/2800"
    assert channel_link(2800, post=32233) == "pointman://channel/2800?post=32233"
    assert channel_link(2800, thread=32206) == "pointman://channel/2800?thread=32206"
    assert channel_link(2800, thread=32206, post=32233) == "pointman://channel/2800?thread=32206&post=32233"
    assert post_link(2800, 32206) == "pointman://channel/2800?post=32206"
    assert post_link(2800, 32233, 32206) == "pointman://channel/2800?thread=32206&post=32233"


def test_parse_knows_only_the_new_forms():
    assert parse("pointman://channel/2800") == Link(2800)
    assert parse("pointman://channel/2800?post=32233") == Link(2800, None, 32233)
    assert parse("pointman://channel/2800?thread=32206") == Link(2800, 32206, None)
    assert parse("pointman://channel/2800?thread=32206&post=32233") == Link(2800, 32206, 32233)
    assert parse("messageboard://channel/2800?post=1") == Link(2800, None, 1)
    assert parse("pointman://channel/2800?post=abc") == Link(2800)
    for old in ("pointman://thread/2800", "pointman://thread/2800?post=32233", "pointman://channel/0",
                "pointman://channel/ch_2800", "https://pointman.ai/channel/2800"):
        assert parse(old) is None, old


def test_a_thread_becomes_its_channel():
    assert rewrite("pointman://thread/2800") == "pointman://channel/2800"
    assert rewrite("see pointman://thread/2800/.") == "see pointman://channel/2800."
    assert rewrite("pointman://thread/2800?post=33052") == "pointman://channel/2800?post=33052"
    assert rewrite("messageboard://thread/2800?post=33052") == "messageboard://channel/2800?post=33052"


def test_a_post_in_a_side_thread_opens_in_its_thread():
    assert rewrite("pointman://thread/2800?post=32233") == "pointman://channel/2800?thread=32206&post=32233"
    assert rewrite("pointman://thread/2800?post=32206") == "pointman://channel/2800?post=32206"


def test_side_becomes_thread():
    # a side pin's link: the post's side thread, the post on top
    assert rewrite("pointman://thread/2800?post=32206&side=1") == "pointman://channel/2800?thread=32206"
    # a side reply's: the thread it's in, at the reply
    assert rewrite("pointman://thread/2800?post=32233&side=1") == "pointman://channel/2800?thread=32206&post=32233"
    # side without a post opened the thread
    assert rewrite("pointman://thread/2800?side=1") == "pointman://channel/2800"


def test_merged_dm_threads_open_in_the_dm():
    # every merged thread is its first post's thread now, the oldest (the DM's own id) too
    assert rewrite("pointman://thread/30210") == "pointman://channel/30210?thread=30210"
    assert rewrite("pointman://thread/30210?post=30210") == "pointman://channel/30210?post=30210"
    assert rewrite("pointman://thread/31000") == "pointman://channel/30210?thread=31000"
    assert rewrite("pointman://thread/31000?post=31000") == "pointman://channel/30210?post=31000"
    assert rewrite("pointman://thread/31000?post=31005") == "pointman://channel/30210?thread=31000&post=31005"
    assert rewrite("pointman://thread/30210?post=30215") == "pointman://channel/30210?thread=30210&post=30215"
    assert rewrite("pointman://thread/31000?post=31000&side=1") == "pointman://channel/30210?thread=31000"


def test_an_old_channel_becomes_its_name():
    assert rewrite("in pointman://channel/5, then") == "in #board-eng, then"
    assert rewrite("[#pm-wake](pointman://channel/12)") == "#pm-wake"
    assert rewrite("[pm-wake](pointman://channel/12)") == "#pm-wake"
    assert rewrite("[pointman://channel/12](pointman://channel/12)") == "#pm-wake"
    assert rewrite("[the wake channel](pointman://channel/12).") == "the wake channel (#pm-wake)."


def test_an_old_dm_channel_becomes_its_dm():
    assert rewrite("pointman://channel/40") == "pointman://channel/30210"
    assert rewrite("[our DM](messageboard://channel/40)") == "[our DM](messageboard://channel/30210)"
    assert rewrite("pointman://channel/40?post=30215") == "pointman://channel/30210?post=30215"
    assert rewrite("[x](pointman://channel/40?post=1)") == "[x](pointman://channel/30210?post=1)"
    assert rewrite("pointman://channel/5?post=1") == "#board-eng"          # a named one is plain text now


def test_what_it_writes_is_never_read_again():
    # DM 30210's new link, and thread 5's new channel link, aren't old channels' links in the same pass
    old = rewrite_board_links("pointman://channel/40 pointman://thread/5 [x](pointman://channel/40)",
                              merged={}, thread_of={}, old_channels={5: "board-eng", 30210: "wrong"},
                              old_dms={40: 30210})
    assert old == "pointman://channel/30210 pointman://channel/5 [x](pointman://channel/30210)"


def test_unknown_old_channels_and_other_links_stay():
    for text in ("pointman://channel/99", "[x](pointman://channel/99)", "pointman://message/33052", "[33052]",
                 "pointman://item/MB-823", "pointman://asset/12?v=2", "https://example.com/thread/5",
                 "pointman://threads/5", "pointman://thread/abc", "pointman://thread/5x"):
        assert rewrite(text) == text, text


def test_bare_thread_ids_become_channel_ids():
    assert rewrite("thread: thr_2800") == "thread: ch_2800"
    assert rewrite('{"thread": "thr_31000"}') == '{"thread": "ch_30210"}'
    assert rewrite("thr_2800x xthr_2800 my_thr_5") == "thr_2800x xthr_2800 my_thr_5"


def test_other_params_and_punctuation():
    assert rewrite("pointman://thread/2800?post=33052&x=1") == "pointman://channel/2800?post=33052&x=1"
    assert rewrite("pointman://thread/2800?x=1") == "pointman://channel/2800?x=1"
    assert rewrite("(pointman://thread/2800?post=33052).") == "(pointman://channel/2800?post=33052)."
    assert rewrite("<pointman://thread/2800>, `pointman://thread/2800`") == \
        "<pointman://channel/2800>, `pointman://channel/2800`"
    assert rewrite("a pointman://thread/1 b pointman://thread/2") == "a pointman://channel/1 b pointman://channel/2"
    assert rewrite("") == "" and rewrite_board_links(None, merged={}, thread_of={}, old_channels={}) == ""
