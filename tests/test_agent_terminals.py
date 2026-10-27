"""Agents drive shells (docs/dev/agent-terminals.md; MB-386 Panel Control, PC2): an agent opens a shell on
its person's screen, or is let read or type in one of theirs, and types and reads there through
`terminal.drive` jobs to the node that holds it. The node decides who may (from the signed open, or a
sealed control); core routes by what the node last said, and audits each drive without its content."""

import json
import threading
import time
from datetime import datetime, timezone

from google.protobuf import json_format

from messageboard.typed.panes import Layout, windows_dict
from tests import stream_wire
from tests.test_board import call, line
from tests.test_pane_agents import placed
from tests.test_terminals import (APP, NODE, TERMS, core, next_of, pair_from, rows, sealed_key, shell,  # noqa: F401
                                  stream, terminal)  # (core: a fixture)

DRIVER_NODE = {**NODE, "kinds": [*NODE["kinds"], "terminal.drive"]}


def layout(core) -> dict:
    """GetPaneLayout's layout, its windows as core keeps them (typed/panes.py's windows_dict)."""
    r = core["c"].get("/v1/workspaces/ws_1/layout", headers=core["james"])
    assert r.status_code == 200, r.text
    lay = r.json()["layout"]
    return {**lay, "windows": windows_dict([json_format.ParseDict(w, Layout.Window()) for w in lay.get("windows", [])])}


def layout_pane(core, n=0):
    from messageboard.server import pane_agents
    return [p for _, p in pane_agents.tree_panes(layout(core)["windows"][0]["tabs"][0]["root"])][n]


def open_shell(core, node, **over):
    """scene opens a shell on James's screen, and his app opens it as the pane says."""
    text, err = call(core["c"], core["scene"], "open_pane", shell={"folder": "~/x"}, machine="studio")
    assert not err and line(text, "address") == "w1:t1:p1", text
    pane = layout_pane(core)
    assert pane["terminal"] == {"kind": "shell", "machine": "studio", "folder": "~/x", "driver": "scene"}
    assert "ask" not in pane and len(pane["ref"]) >= 16          # no card, no tap (James, 1018 [7321])
    key, _ = sealed_key()
    body = shell(key, folder="~/x", driver={"name": pane["terminal"]["driver"]}, paneRef=pane["ref"], **over)
    tid = terminal(core["c"].post(TERMS, headers=core["james"], json=body))["id"]
    cmd = next_of(node, "command")
    assert cmd["kind"] == "terminal.open"
    return tid, cmd


def tool(core, name, **args):
    """An MCP call in a thread of its own, as the agent waits on it while the node answers here."""
    out = {}
    t = threading.Thread(target=lambda: out.update(zip(("text", "err"), call(core["c"], core["scene"], name, **args))))
    t.start()
    return t, out


def answer(core, cmd, status="done", **body):
    r = core["c"].patch(f"/api/requests/{cmd['id']}", headers=core["mac"], json={"status": status, **body})
    assert r.status_code == 200, r.text


def test_an_agent_opens_a_shell_and_types_in_it_while_the_person_watches(core):
    with stream(core["c"], core["mac"], DRIVER_NODE) as node, stream(core["c"], core["james"], APP):
        tid, cmd = open_shell(core, node)
        p = cmd["params"]
        assert p["driver"] == "scene" and p["driver_mode"] == "type" and time.time() < p["driver_until"] <= time.time() + 3601
        node.send_json({"t": "term_ctl", "id": tid, "op": "opened", "cols": 80, "rows": 24})

        t, out = tool(core, "send_terminal", address="w1:t1:p1", text="ls -la", keys=["Enter"])
        drive = next_of(node, "command")
        assert drive["kind"] == "terminal.drive" and drive["params"] == {
            "terminal": tid, "handle": "scene", "op": "send", "text": "ls -la", "keys": ["Enter"]}
        answer(core, drive, result={"text": "$ ls -la\ntotal 0\n$ "})
        t.join(10)
        assert not out["err"] and out["text"].startswith("screen:") and "total 0" in out["text"], out   # the screen after

        t, out = tool(core, "wait_terminal", address="w1:t1:p1", pattern=r"\$ $", timeout="3s")
        drive = next_of(node, "command")
        assert drive["params"]["op"] == "wait" and drive["params"]["pattern"] == r"\$ $" and drive["params"]["timeout"] == 3
        answer(core, drive, result={"text": "$ ", "matched": False})
        t.join(10)
        assert not out["err"] and "seen: true" not in out["text"] and line(out["text"], "screen") == "$", out  # not seen

        text, err = call(core["c"], core["scene"], "read_terminal", address="w1:t1:p1", lines=5000)
        assert err and "lines" in text, text                        # at most the scrollback
        t, out = tool(core, "read_terminal", address="w1:t1:p1", lines=1000)
        drive = next_of(node, "command")
        assert drive["params"]["lines"] == 1000
        answer(core, drive, "failed", message="James took back the keys")
        t.join(10)
        assert out["err"] and "took back" in out["text"], out

        text, err = call(core["c"], core["scene"], "read_pane_layout")
        assert not err, text
        pane = placed(text)["w1:t1:p1"]
        assert pane["pane"]["terminal"] == {"kind": "shell", "machine": "studio", "folder": "~/x", "driver": "scene"}
        assert (pane["open"], pane["driver"].split()[0], pane["mode"]) == ("true", "@scene", "type"), text
        # the same pane on another device sharing the layout: the first to open it holds it (the same app
        # opening it again closes its own first: test_terminals, ttyapp in thread 6653 [7836])
        key, _ = sealed_key()
        r = core["c"].post(TERMS, headers=pair_from(core["c"], core["james"], "Mac app"), json=shell(
            key, driver={"name": "scene"}, paneRef=layout_pane(core)["ref"]))
        assert r.status_code == 409 and "another of your devices" in r.text
    audit = [json.loads(r["detail"]) for r in rows(core, "SELECT detail FROM audit WHERE action = 'terminal.driven' ORDER BY id")]
    assert [a["op"] for a in audit] == ["send", "wait", "read"] and audit[0]["bytes"] == len("ls -la") + len("Enter")
    assert all("text" not in a and "pattern" not in a for a in audit)           # never what was typed or read
    for r in rows(core, "SELECT params, result FROM requests WHERE kind = 'terminal.drive'"):
        assert set(json.loads(r["params"])) == {"terminal", "handle", "op"} and r["result"] is None, r


def test_the_node_says_who_may_drive_and_core_routes_by_it(core):
    with stream(core["c"], core["mac"], DRIVER_NODE) as node, stream(core["c"], core["james"], APP) as app:
        tid, _ = open_shell(core, node)
        # James takes it back (a sealed control the node obeys); the node says so, and his apps hear it
        node.send_text(stream_wire.text_with({"t": "term_ctl", "id": tid, "op": "driver", "handle": "scene", "until": 5,
                                              "mode": "type"}, "termCtl.driver.mode", None))      # no mode: dropped
        node.send_json({"t": "term_ctl", "id": tid, "op": "driver", "handle": None})
        assert next_of(app, "term_ctl") == {"t": "term_ctl", "id": tid, "op": "driver", "handle": None, "until": None,
                                            "mode": None}
        time.sleep(0.2)
        text, err = call(core["c"], core["scene"], "send_terminal", address="w1:t1:p1", text="rm -rf /")
        assert err and "no agent may use" in text and "Let @scene" in text, text
        text, err = call(core["c"], core["scene"], "read_pane_layout")
        pane = placed(text)["w1:t1:p1"]
        assert not err and pane["open"] == "true" and "driver" not in pane, text        # no agent may use it
        # then lets it read, and no more
        until = int(time.time()) + 600
        node.send_json({"t": "term_ctl", "id": tid, "op": "driver", "handle": "scene", "until": until, "mode": "read"})
        assert next_of(app, "term_ctl")["mode"] == "read"
        time.sleep(0.2)
        text, err = call(core["c"], core["scene"], "send_terminal", address="w1:t1:p1", text="ls")
        assert err and "only read" in text, text
        t, out = tool(core, "read_terminal", address="w1:t1:p1")
        answer(core, next_of(node, "command"), result={"text": "hello"})
        t.join(10)
        assert out == {"text": "screen: hello", "err": False}
        text, err = call(core["c"], core["scene"], "read_terminal", address="w1:t1:p9")
        assert err and "no pane 9" in text, text


def test_a_driver_is_signed_with_the_open_and_only_a_shell_has_one(core):
    with stream(core["c"], core["mac"], DRIVER_NODE):
        key, _ = sealed_key()
        r = core["c"].post(TERMS, headers=core["james"], json=shell(key, kind="KIND_SESSION", agent={"name": "scene"},
                                                                    driver={"name": "scene"}))
        assert r.status_code == 400 and "only a shell" in r.text
        r = core["c"].post(TERMS, headers=core["james"], json=shell(key, driver={"name": "nobody"}))
        assert r.status_code == 404
        later = datetime.fromtimestamp(int(time.time()) + 9 * 3600, timezone.utc).isoformat().replace("+00:00", "Z")
        r = core["c"].post(TERMS, headers=core["james"], json=shell(key, driver={"name": "scene"}, driverUntil=later))
        assert r.status_code == 400 and "8 hours" in r.text


def test_a_shell_nobody_opened_yet_or_a_pane_that_isnt_one_says_so(core, monkeypatch):
    from messageboard.typed import terminals
    monkeypatch.setattr(terminals, "OPEN_WAIT", 0.3)
    with stream(core["c"], core["mac"], DRIVER_NODE):                        # studio's node has been here: core knows it
        pass
    text, err = call(core["c"], core["scene"], "open_pane", shell={}, machine="studio")      # a prompt in ~
    assert not err, text
    text, err = call(core["c"], core["scene"], "read_terminal", address="w1:t1:p1")
    assert err and "isn't open yet" in text, text
    text, err = call(core["c"], core["scene"], "open_pane", list="workflows")
    assert not err, text
    text, err = call(core["c"], core["scene"], "read_terminal", address="w1:t1:p2")
    assert err and "isn't a shell" in text, text
    text, err = call(core["c"], core["scene"], "send_terminal", address="w1:t1:p1", keys=["Enter; rm"])
    assert err and "keys" in text, text                                       # not a key's name
    text, err = call(core["c"], core["scene"], "wait_terminal", address="w1:t1:p1", pattern=r"(?<=\$) ")
    assert err and "lookarounds" in text, text
    text, err = call(core["c"], core["scene"], "open_pane", shell={"folder": "~"})
    assert err and "a shell needs its machine" in text, text


def test_an_agent_opens_a_shell_that_starts_a_program(core):
    """EXT-16: open_pane(shell={..., "command"}) puts it on the pane, for the app to open and sign; one line only,
    and only on a shell, in the layout too."""
    with stream(core["c"], core["mac"], DRIVER_NODE):                        # studio's node has been here: core knows it
        pass
    text, err = call(core["c"], core["scene"], "open_pane", shell={"folder": "~/x", "command": "nvim ."}, machine="studio")
    assert not err and line(text, "address") == "w1:t1:p1", text
    assert layout_pane(core)["terminal"] == {"kind": "shell", "machine": "studio", "folder": "~/x", "command": "nvim .",
                                             "driver": "scene"}
    text, err = call(core["c"], core["scene"], "read_pane_layout")
    assert not err, text
    pane = placed(text)["w1:t1:p1"]
    assert pane["pane"]["terminal"]["command"] == "nvim ." and pane["shell"] == "" and "open" not in pane, text  # not open yet
    for bad in ("nvim .\nrm -rf ~", ""):
        text, err = call(core["c"], core["scene"], "open_pane", shell={"command": bad}, machine="studio")
        assert err and "shell: command, " in text, (bad, text)
    for bad in ("x" * 1025, 7):                                  # (the request's own checks: at most 1000, text)
        text, err = call(core["c"], core["scene"], "open_pane", shell={"command": bad}, machine="studio")
        assert err and "command" in text, (bad, text)
    lay = layout(core)
    pane = lay["windows"][0]["tabs"][0]["root"]["pane"]
    for term in ({**pane["terminal"], "command": "ls\nrm"}, {"kind": "session", "handle": "scene", "command": "ls"}):
        tabs = [{"title": "x", "root": {"pane": {**pane, "terminal": term}}}]
        r = core["c"].patch("/v1/workspaces/ws_1/layout", headers=core["james"],
                            json={"version": lay["version"], "windows": [{"tabs": tabs}]})
        assert r.status_code == 400 and "a terminal's command is a shell's" in r.text, r.text
