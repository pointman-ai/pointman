"""P3's verbs (MB-332: push, sync's old names, projects, tasks, pair) in the Rust `pointman` against the
Python one, end to end on a throwaway local core (scripts/local_core.py --s3, so uploads take the
bucket's way). Each command runs in both, on the same agent.toml, and what they print must match; for
push, what each published must match too (kinds, roles, names, mime types, sizes, meta: only the
proxies' bytes differ, ffmpeg's against Pillow's). Never touches the production core, this machine's
agent.toml, its node's state or any real token; nothing passes through to a Python `pointman`.

    cargo build && PYTHONDONTWRITEBYTECODE=1 ../.venv/bin/python scripts/e2e_board.py [--bin target/debug/pointman]
"""

from __future__ import annotations

import argparse
import json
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
from e2e_local_core import NODE_DIR, REPO, free_port, wait_until  # noqa: E402

PROJECT = '''# Our plan for the board
[project]
key = "MB"
title = "Message Board"
owner = "@james"

[epic.projects]
title = "Projects in core"
owner = "@scene"

[task.spec]
title = "Syntax spec"   # pm's
parent = "projects"
owner = "@scene"

[task.core]
title = "Core model"
parent = "projects"
needs = ["spec"]
'''

failures: list[str] = []


def ffmpeg(*args: str) -> None:
    subprocess.run(["ffmpeg", "-v", "error", "-y", *args], check=True)


def media(root: Path) -> None:
    """A folder of each kind push builds (Blender's left out: it's slow, and may not be there)."""
    shots, page = root / "proj/shots", root / "proj/page"
    shots.mkdir(parents=True)
    page.mkdir()
    (root / "proj/.hidden").mkdir()
    ffmpeg("-f", "lavfi", "-i", "testsrc=size=640x360:rate=30", "-f", "lavfi", "-i", "sine=frequency=440", "-t", "2",
           "-c:v", "libx264", "-pix_fmt", "yuv444p", "-c:a", "pcm_s16le", str(shots / "clip.mov"))
    ffmpeg("-f", "lavfi", "-i", "testsrc=size=800x600", "-frames:v", "1", str(shots / "frame.png"))
    ffmpeg("-f", "lavfi", "-i", "color=c=red@0.5:s=5000x300,format=rgba", "-frames:v", "1", str(shots / "wide.png"))
    ffmpeg("-f", "lavfi", "-i", "sine=frequency=220", "-t", "2", str(root / "proj/tone.wav"))
    (root / "proj/notes.md").write_text("# Notes\nhello\n")
    shutil.copy(shots / "frame.png", page / "a.png")
    shutil.copy(shots / "frame.png", root / "proj/.hidden/x.png")
    (page / "index.html").write_text('<html><title> A/B </title><img src="a.png"><audio src="../tone.wav"></html>')


class Both:
    """The Rust and the Python `pointman`, on the same environment."""

    def __init__(self, rust: str, env: dict, cwd: Path):
        self.rust, self.env, self.cwd = rust, env, cwd

    def run(self, which: str, *args: str) -> str:
        cmd = [self.rust, *args] if which == "rust" else [sys.executable, "-m", "messageboard.cli", *args]
        # bytes, so push's \r stays (text mode makes each \r a new line)
        r = subprocess.run(cmd, env=self.env, cwd=self.cwd, capture_output=True, timeout=600)
        out = (r.stdout + r.stderr).decode()
        if which == "rust":
            out = re.sub(r"(?m)^Error: ", "", out)      # anyhow's prefix; Python's SystemExit has none
        return out

    def same(self, *args: str, keep=lambda s: s) -> None:
        r, p = keep(self.run("rust", *args)), keep(self.run("python", *args))
        if r == p:
            print(f"same: pointman {' '.join(args)}")
        else:
            failures.append(f"pointman {' '.join(args)}")
            print(f"DIFF: pointman {' '.join(args)}\n  rust:   {r!r}\n  python: {p!r}")


def finals(out: str) -> list[str]:
    """push's lines once each file is done (the progress lines before them rewritten with \\r)."""
    return [line.split("\r")[-1].rstrip() for line in out.split("\n") if line.strip()]


def published(web: httpx.Client, asset_id: int) -> list[dict]:
    """Each version of an asset, newest first, as what the apps get of it (bytes aside)."""
    a = web.get(f"/api/assets/{asset_id}").json()
    return [{"kind": a["kind"], "meta": v["meta"], "caption": v["caption"],
             "files": [{k: f.get(k) for k in ("role", "name", "mime", "path", "width", "height")}
                       for f in v["files"]]} for v in a["versions"]]


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--bin", default=str(NODE_DIR / "target/debug/pointman"))
    a = ap.parse_args()
    # a short path: core's embedded Postgres keeps its socket in there, and a socket's path is short
    scratch = Path(tempfile.mkdtemp(prefix="e2e-board-", dir="/tmp"))
    port = free_port()
    env = {k: v for k, v in os.environ.items() if not k.startswith(("MB_", "DAILIES_", "POINTMAN_"))}
    env["PYTHONDONTWRITEBYTECODE"] = "1"
    core = subprocess.Popen([sys.executable, str(HERE / "local_core.py"), "--dir", str(scratch / "core"), "--port",
                             str(port), "--s3"], stdout=subprocess.PIPE, stderr=open(scratch / "core.log", "a"),
                            env=env, text=True)
    try:
        info = json.loads(core.stdout.readline())
        server = info["server"]
        wait_until(lambda: httpx.get(server + "/", timeout=1).status_code < 500, 30, "core to start")
        token = {k: Path(info[f"{k}_token_file"]).read_text().strip() for k in ("node", "session", "person")}
        root = scratch / "root"
        media(root)
        (scratch / "agent.toml").write_text(f'server = "{server}"\ntoken = "{token["node"]}"\nroot = "{root}"\n'
                                            f'name = "e2e-board"\nprojects_token = "{token["session"]}"\n')
        # 127.1 is 127.0.0.1, but not a local core to `pair`, which then makes the token through core
        (scratch / "agent-pair.toml").write_text(f'server = "{server.replace("127.0.0.1", "127.1")}"\n'
                                                 f'token = "{token["node"]}"\nroot = "{root}"\n'
                                                 f'admin_token = "{token["person"]}"\n')
        env.update(MB_AGENT_CONFIG=str(scratch / "agent.toml"), MB_AGENT_STATE=str(scratch / "state"),
                   MB_AGENT_CACHE=str(scratch / "cache"), POINTMAN_PYTHON_CLI="/nonexistent",
                   PYTHONPATH=str(REPO / "src"))
        both = Both(a.bin, env, scratch)
        web = httpx.Client(base_url=server, headers={"Authorization": f"Bearer {token['person']}"}, timeout=60)

        # push: Rust first, then Python, each into a thread of its own; each asset then has a version
        # from each (or one, where both built the same bytes)
        lines = {}
        for which in ("rust", "python"):
            out = both.run(which, "push", "root/proj", "--channel", "#general", "--title", f"{which} push",
                           "-m", "look", "--by", "e2e")
            lines[which] = finals(out)
            print(f"{which} push:\n  " + "\n  ".join(lines[which]))
        shape = [re.sub(r"v\d+( \(unchanged\))? -> asset \d+, posted \[\d+\]", "vN -> asset N, posted [N]", s)
                 for s in lines["rust"]]
        if shape != [re.sub(r"v\d+( \(unchanged\))? -> asset \d+, posted \[\d+\]", "vN -> asset N, posted [N]", s)
                     for s in lines["python"]] or len(shape) != 7 or any(".hidden" in s for s in shape):
            failures.append("push's lines")
        for line in lines["rust"]:
            asset = int(re.search(r"asset (\d+)", line).group(1))
            versions = published(web, asset)
            if len(versions) == 2 and versions[0] != versions[1]:
                failures.append(f"push: what asset {asset} published")
                print(f"DIFF: asset {asset}\n  python: {versions[0]}\n  rust:   {versions[1]}")
            else:
                print(f"same: asset {asset} ({versions[0]['kind']}, {len(versions)} version(s))")
        both.same("push", "root/proj/shots/frame.png",
                  keep=lambda s: [re.sub(r"v\d+( \(unchanged\))?", "vN", line) for line in finals(s)[-2:]])
        for args in (["push", "/tmp/elsewhere.png"], ["push", "root/proj/notes.md", "--channel", "#general"],
                     ["push"], ["push", "a", "b", "--watch"], ["push", "--watching"]):
            both.same(*args)

        # watching, and sync's old names for it
        out = both.run("rust", "push", "root/proj/shots", "--watch", "--channel", "#general", "--title", "Renders")
        print(out.strip())
        both.same("push", "--watching")
        both.same("sync", "list")
        both.run("python", "sync", "add", "proj/page", "--thread", "1", "--existing")
        both.same("push", "--watching")
        print(both.run("rust", "sync", "remove", "1").strip(), "/", both.run("python", "push", "--unwatch", "2").strip())
        both.same("push", "--watching")
        # Python's ends in a traceback here (cmd_sync doesn't catch ServerError): the Rust one says it
        if "no sync 99" not in both.run("rust", "push", "--unwatch", "99"):
            failures.append("push --unwatch 99")

        # projects and tasks
        pj = scratch / "pj"
        pj.mkdir()
        for name in ("rust", "python"):
            (pj / f"{name}.toml").write_text(PROJECT)
        print(both.run("rust", "projects", "apply", "pj/rust.toml").strip())
        print(both.run("python", "projects", "apply", "pj/python.toml").strip())
        if (pj / "rust.toml").read_text().split("\n", 1)[1] != (pj / "python.toml").read_text().split("\n", 1)[1]:
            failures.append("projects apply: the file written back")
        for args in (["projects", "list"], ["projects", "export", "MB"], ["projects", "export", "workspace"],
                     ["projects", "export", "NOPE"], ["projects", "export"], ["projects", "apply"],
                     ["tasks", "search", "core"], ["tasks", "search", "MB-1"], ["tasks", "search", "zzz"],
                     ["tasks", "search", "zzz", "--all"], ["tasks", "search", "spec", "--mine", "--project", "mb"],
                     ["tasks", "search", "core", "--json"], ["tasks", "search", "core", "--token", "nope"]):
            both.same(*args)
        (pj / "bad.toml").write_text('[project]\nkey = "MB"\ntitle = 3\n[task.x]\ntitle = "x"\nparent = "no"\n')
        (pj / "broken.toml").write_text('[project\nkey = "MB"\n')
        (pj / "nokey.toml").write_text('[project]\ntitle = "x"\n')
        (pj / "wrong.toml").write_text('# pointman: MB revision 1 (x)\n[project]\nkey = "AB"\ntitle = "x"\n')
        for f in ("bad", "broken", "nokey", "wrong"):
            both.same("projects", "apply", f"pj/{f}.toml")
        # a conflict: the board changed the title since the file's revision, and the file did too
        both.run("rust", "projects", "export", "MB", "-o", "pj/base.toml")
        base = (pj / "base.toml").read_text()
        (pj / "edit.toml").write_text(base.replace('"Core model"', '"Core A"'))
        both.run("rust", "projects", "apply", "pj/edit.toml")
        (pj / "mine.toml").write_text(base.replace('"Core model"', "\"Core B's\""))
        both.same("projects", "apply", "pj/mine.toml")

        # pair: the same lines (the token, and so the QR code, differs)
        env["MB_AGENT_CONFIG"] = str(scratch / "agent-pair.toml")
        both.same("pair", "--name", "e2e-phone", keep=lambda s: [re.sub(r"token=[^&]+", "token=T", line)
                                                                 for line in s.splitlines()
                                                                 if not re.fullmatch("[█▀▄ ]*", line)])
    finally:
        core.terminate()
        core.wait(10)
    if failures:
        raise SystemExit(f"{len(failures)} differ: {failures} (scratch: {scratch})")
    shutil.rmtree(scratch, ignore_errors=True)
    print("all the same")


if __name__ == "__main__":
    main()
