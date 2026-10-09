"""P4 (MB-333) end to end: the Rust `pointman secrets add | list | remove | allow | disallow` against a real
local core (scripts/local_core.py), beside the Python command, and what it seals opens where it should.

- studio is a Rust node (`pointman run`, the secret kinds) with its own key; James approves it with the Rust
  `pointman machine approve`.
- Each verb runs twice on items of their own, once in Rust and once in Python, with the same agent.toml
  (core, the machine's token, and James's admin_token, so no Keychain is asked): their printed lines must
  match, the item's name aside.
- Rust's `add` sealed it on this machine: @scene asks for a ticket (use_secret, through `pointman mcp` on
  studio's socket), and `pointman secrets run` on studio gets the value, typed, piped or given.
- The value is in no request, answer, log or table core keeps.

Never touches the production core or any real token, key or Keychain.

    cd node && cargo build --release
    PYTHONDONTWRITEBYTECODE=1 ../.venv/bin/python scripts/e2e_secrets_cli.py
"""

from __future__ import annotations

import argparse
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

import httpx

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(HERE.parents[1] / "src"))
from e2e_local_core import NODE_DIR, Core, free_port, wait_until  # noqa: E402
from e2e_secrets import Node, Session  # noqa: E402

VALUE = "glc_e2e-not-for-core-4f1d"            # made up
PIPED = "piped-e2e-value 7c2a"
TYPED = "typed-e2e-value 91be"


def in_a_terminal(argv: list[str], env: dict, typed: str | None) -> tuple[int, str, bool]:
    """argv in a terminal of its own (a pty): at the hidden prompt, `typed` and Enter, or Ctrl-C for None.
    Its exit code (-signal when killed), everything the terminal showed, and whether echo is on after."""
    import pty
    import select
    import termios

    pid, fd = pty.fork()
    if pid == 0:
        os.execve(argv[0], argv, env)
    shown, sent = b"", False
    while True:
        if not select.select([fd], [], [], 30)[0]:
            break
        try:
            chunk = os.read(fd, 1024)
        except OSError:
            break
        if not chunk:
            break
        shown += chunk
        if not sent and b"value (not shown): " in shown:
            os.write(fd, typed.encode() + b"\n" if typed is not None else b"\x03")
            sent = True
    echo = bool(termios.tcgetattr(fd)[3] & termios.ECHO)
    _, status = os.waitpid(pid, 0)
    os.close(fd)
    return os.waitstatus_to_exitcode(status), shown.decode(errors="replace").replace("\r\n", "\n"), echo


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", default=str(NODE_DIR / "target/release/pointman"))
    ap.add_argument("--keep", action="store_true")
    a = ap.parse_args()
    binary = Path(a.bin)
    scratch = Path(tempfile.mkdtemp(prefix="mbp4-")).resolve()
    core = Core(scratch / "core", free_port(), scratch / "core.log",
                tokens=["mac:daemon:agent", "scene:member:agent", "james:admin:human"])
    nodes: list[Node] = []
    sessions: list[Session] = []
    printed: list[str] = []
    try:
        info = core.start()
        url, files = info["server"], info["tokens"]
        tok = {k: Path(v).read_text().strip() for k, v in files.items()}
        james, mac = ({"Authorization": f"Bearer {tok[k]}"} for k in ("james", "mac"))
        http = httpx.Client(base_url=url, timeout=30)

        studio = Node(binary, scratch, url, files["mac"], "studio-rs", "studio")
        nodes.append(studio)
        home = scratch / "home-cli"
        home.mkdir()
        config = scratch / "agent.toml"
        config.write_text(f'server = "{url}"\ntoken = "{tok["mac"]}"\nname = "studio"\nroot = "{home}"\n'
                          f'admin_token = "{tok["james"]}"\n')
        env = {k: v for k, v in os.environ.items() if not k.startswith(("MB_", "POINTMAN_", "CLAUDE", "DAILIES_"))}
        env.update(HOME=str(home), POINTMAN_AGENT_CONFIG=str(config), PYTHONDONTWRITEBYTECODE="1",
                   PYTHONPATH=str(HERE.parents[1] / "src"))

        def run(which: str, *args: str, stdin: str = "", ok: bool = True) -> subprocess.CompletedProcess:
            cmd = [str(binary)] if which == "rust" else [sys.executable, "-c", "from messageboard.cli import main; main()"]
            r = subprocess.run([*cmd, *args], input=stdin, capture_output=True, text=True, env=env, timeout=60)
            printed.extend([r.stdout, r.stderr])
            if ok:
                assert r.returncode == 0, f"{which} {args}: {r.returncode}\n{r.stdout}\n{r.stderr}"
            return r

        def both(rust_args: list[str], py_args: list[str], same: dict[str, str], stdin: str = "") -> str:
            """Each command's stdout; Python's, with its own names put back to Rust's, must be Rust's."""
            r, p = run("rust", *rust_args, stdin=stdin).stdout, run("python", *py_args, stdin=stdin).stdout
            for py, rs in same.items():
                p = p.replace(py, rs)
            assert r == p, f"rust and python differ:\n  rust:   {r!r}\n  python: {p!r}"
            return r

        fp = studio.fingerprint()
        wait_until(lambda: {m["machine"]: m for m in http.get("/api/machines", headers=james).json()}.get("studio"),
                   10, "studio's key in core")
        out = run("rust", "machine", "approve", "studio", "--fingerprint", fp).stdout
        assert out.startswith("Approved studio"), out
        print(f"ok  studio's key {fp} approved with the Rust `pointman machine approve`")

        # ---- add, given and piped, beside Python's
        names = {"PY_KEY": "RS_KEY", "PY_PIPED": "RS_PIPED"}
        out = both(["secrets", "add", "RS_KEY", VALUE, "--access", "@scene", "--note", "e2e"],
                   ["secrets", "add", "PY_KEY", VALUE, "--access", "@scene", "--note", "e2e"], names)
        assert out == "Stored RS_KEY (version 1), sealed to studio. Core never had the value.\n", out
        out = both(["secrets", "add", "RS_PIPED", "--access", "scene"], ["secrets", "add", "PY_PIPED", "--access", "scene"],
                   names, stdin=PIPED + "\n")
        print(f"ok  add (given, and piped): same line from both: {out.strip()!r}")
        r = run("rust", "secrets", "add", "RS_EMPTY", ok=False)
        assert r.returncode == 1 and "pointman secrets add: no value, so nothing stored" in r.stderr, r
        print("ok  add with nothing piped stores nothing, as Python")
        python = [sys.executable, "-c", "from messageboard.cli import main; main()"]
        code, rs, echo = in_a_terminal([str(binary), "secrets", "add", "RS_TYPED", "--access", "@scene"], env, TYPED)
        assert code == 0 and echo, (code, rs)
        code, py, _ = in_a_terminal([*python, "secrets", "add", "PY_TYPED", "--access", "@scene"], env, TYPED)
        assert code == 0, (code, py)
        printed.extend([rs, py])
        rs = rs.replace("agent.toml's admin_token can be read by any agent here: `pointman token keep` moves it into "
                        "the Keychain\n", "")
        py = py.replace("agent.toml's admin_token can be read by any agent here: `pointman token keep` moves it into "
                        "the Keychain\n", "")
        assert rs == py.replace("PY_TYPED", "RS_TYPED") == \
            "value (not shown): \nStored RS_TYPED (version 1), sealed to studio. Core never had the value.\n", (rs, py)
        code, shown, echo = in_a_terminal([str(binary), "secrets", "add", "RS_CANCELLED"], env, None)
        assert code == -2 and echo, (code, shown, echo)
        print(f"ok  typed at the hidden prompt: the terminal shows what Python's getpass showed ({rs!r}), never the "
              "value; Ctrl-C there leaves echo on")

        # ---- the seals Rust made open on studio, through a ticket, as an agent uses them
        general = next(c["id"] for c in http.get("/api/channels", headers=james).json() if c.get("name") == "general")
        tid = http.post(f"/api/channels/{general}/threads", headers=james, json={"title": "P4", "body": "@scene"}).json()["id"]
        assert http.post("/api/runs", headers=mac, json={"handle": "scene", "message_id": tid, "session_id": "S0"}).status_code == 200
        scene = Session(binary, studio, tok["scene"], "S0", scratch / "relays.log")
        sessions.append(scene)
        for name, want in (("RS_KEY", VALUE), ("RS_PIPED", PIPED), ("RS_TYPED", TYPED), ("PY_KEY", VALUE)):
            text, err = scene.tool("use_secret", secret_id=name, wait_seconds=15)
            printed.append(text)
            assert not err, text
            ticket = re.search(r"secrets run (\S+) --", text).group(1)
            env["WANT"] = want
            r = run("rust", "secrets", "run", ticket, "--key-file", str(studio.key_file), "--",
                    "sh", "-c", f'test "${name}" = "$WANT" && echo opened', stdin="")
            assert r.stdout.strip() == "opened", (name, r.stdout, r.stderr)
        env.pop("WANT", None)
        print("ok  @scene's tickets open RS_KEY, RS_PIPED and RS_TYPED (sealed by Rust) and PY_KEY on studio, with "
              "the values given")

        # ---- list, allow, disallow, remove
        listed = run("rust", "secrets", "list").stdout
        assert listed == run("python", "secrets", "list").stdout, "list differs"
        lines = {line.split()[0]: line for line in listed.splitlines()}
        assert lines["RS_KEY"] == f"{'RS_KEY':<28} v1  for @james, @scene  on studio", lines
        print(f"ok  list: the same from both: {lines['RS_KEY']!r}")
        out = both(["secrets", "allow", "RS_KEY", "@mac"], ["secrets", "allow", "PY_KEY", "@mac"], names)
        assert out.startswith("@mac may use RS_KEY. It's for @james, @scene, @mac now. Tell an agent"), out
        out = both(["secrets", "disallow", "RS_KEY", "mac", "@scene"], ["secrets", "disallow", "PY_KEY", "mac", "@scene"], names)
        assert out == "@mac, @scene can no longer use RS_KEY. It's for @james now.\n", out
        item = http.get("/v1/workspaces/ws_1/secrets/RS_KEY", headers=james).json()
        assert item["access"] == ["james"], item
        r = run("rust", "secrets", "allow", "RS_KEY", "@nobody-here", ok=False)
        assert r.returncode == 1 and "member" in r.stderr, r
        print(f"ok  allow and disallow: the same lines from both; core's list after: {item['access']}")
        out = both(["secrets", "remove", "RS_PIPED"], ["secrets", "remove", "PY_PIPED"], names)
        assert out == "Removed RS_PIPED: nothing can use it any more.\n", out
        assert "RS_PIPED" not in run("rust", "secrets", "list").stdout
        print(f"ok  remove: {out.strip()!r}")

        # ---- the value is nowhere core or anything here keeps
        with core.db() as db:
            stored = "".join(str(row) for t in ("secrets", "secret_seals", "vault_items", "audit", "messages")
                             for row in db.execute(f"SELECT * FROM {t}").fetchall())
        places = {"core's database": stored, "core's log": core.log.read_text(), "studio's log": studio.log.read_text(),
                  "what the commands printed": "\n".join(printed), "the relay's log": (scratch / "relays.log").read_text()}
        for where, text in places.items():
            for v in (VALUE, PIPED, TYPED):
                assert v not in text and v.encode().hex() not in text, f"the value is in {where}"
        print(f"ok  no value in: {', '.join(places)}")
    finally:
        for s in sessions:
            try:
                s.close()
            except Exception:  # noqa: BLE001
                pass
        for n in nodes:
            n.stop()
        core.stop()
        if a.keep:
            print("kept", scratch)
        else:
            shutil.rmtree(scratch, ignore_errors=True)


if __name__ == "__main__":
    main()
