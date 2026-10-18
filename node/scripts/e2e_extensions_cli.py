"""P1 (MB-330) end to end: the Rust `pointman add | upgrade | remove | list | agent` against a real local core
(scripts/local_core.py), beside the Python command.

- Two machines of their own, both the node "studio" on the same core with the same node token and James's
  admin_token (so no Keychain is asked), each with its own extensions folder, state and allowlist.
- Each command runs on one in Rust and on the other in Python: the exit code and printed lines must match,
  the machines' folders and job ids aside, and in the end their files must match too (what's installed,
  enabled.json, requirements.json, failed.json, node-allow.toml).
- The catalogue is tests/fixtures/extensions' (copies of blender, resolve, …, as their own repos release them), put
  in by local_core.py: nothing comes from GitHub.

Never touches the production core, this machine's node, its services or its Keychain: each command runs
with a scratch home, and fakes of uv, launchctl, systemctl, security and claude first on its PATH.

    cd node && cargo build
    PYTHONDONTWRITEBYTECODE=1 ../.venv/bin/python scripts/e2e_extensions_cli.py
"""

from __future__ import annotations

import argparse
import json
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

import httpx

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from e2e_local_core import NODE_DIR, REPO, Core, free_port  # noqa: E402

FAKES = ("uv", "launchctl", "systemctl", "security", "claude")
FIXTURES = REPO / "tests" / "fixtures" / "extensions"
# the Python CLI says this each time it asks for your token; the Rust one asks once
ADMIN_NOTE = "agent.toml's admin_token can be read by any agent here"


class Machine:
    def __init__(self, root: Path, argv: list[str], server: str, token: str, admin: str):
        self.root, self.argv = root, argv
        for d in ("home", "bin", "tmp", "dailies"):
            (root / d).mkdir(parents=True, exist_ok=True)
        (root / "agent.toml").write_text(
            f'server = "{server}"\ntoken = "{token}"\nadmin_token = "{admin}"\nname = "studio"\n'
            f'root = "{root / "dailies"}"\nextensions_dir = "{root / "installed"}"\n', encoding="utf-8")
        for fake in FAKES:
            p = root / "bin" / fake
            p.write_text(f'#!/bin/sh\necho "$@" >> "{root}/{fake}.ran"\nexit 1\n', encoding="utf-8")
            p.chmod(0o755)

    def run(self, args: list[str]) -> tuple[int, str, str]:
        env = {"HOME": str(self.root / "home"), "PATH": f"{self.root / 'bin'}:/usr/bin:/bin",
               "TMPDIR": str(self.root / "tmp"), "PYTHONPATH": str(REPO / "src"), "PYTHONDONTWRITEBYTECODE": "1",
               "MB_AGENT_CONFIG": str(self.root / "agent.toml"), "MB_AGENT_STATE": str(self.root / "state"),
               "MB_NODE_ALLOW": str(self.root / "node-allow.toml")}
        r = subprocess.run([*self.argv, *args], capture_output=True, text=True, env=env, timeout=120)
        clean = lambda s: re.sub(r"job_\w+", "job_?", s.replace(str(self.root), "<M>"))  # noqa: E731
        err = "".join(ln for ln in r.stderr.splitlines(keepends=True) if ADMIN_NOTE not in ln)
        return r.returncode, clean(r.stdout), clean(err)

    def files(self) -> dict[str, str]:
        out = {}
        for base in (self.root / "installed", self.root / "state"):
            for p in sorted(base.rglob("*")) if base.exists() else []:
                if p.is_file() and "__pycache__" not in p.parts:
                    text = p.read_text(encoding="utf-8", errors="replace")
                    out[str(p.relative_to(self.root))] = json.loads(text) if p.suffix == ".json" else text
        out["node-allow.toml"] = (self.root / "node-allow.toml").read_text() if (self.root / "node-allow.toml").exists() \
            else None
        return out

    def older(self, ext_id: str, version: str) -> None:
        """The installed copy, renamed and relabelled as an older release."""
        base = self.root / "installed" / ext_id
        (now,) = [d for d in base.iterdir() if not d.name.startswith(".")]
        toml = now / "extension.toml"
        toml.write_text(toml.read_text().replace(f'version = "{now.name}"', f'version = "{version}"', 1))
        now.rename(base / version)


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", default=str(NODE_DIR / "target/debug/pointman"))
    ap.add_argument("--keep", action="store_true", help="leave the scratch folder")
    a = ap.parse_args()
    scratch = Path(tempfile.mkdtemp(prefix="mbp1-")).resolve()
    core = Core(scratch / "core", free_port(), scratch / "core.log",
                tokens=["localnode:daemon:agent", "mac:daemon:agent", "scene:member:agent", "james:admin:human"],
                extensions=FIXTURES)
    info = core.start()
    failures = []
    try:
        tok = {n: Path(p).read_text().strip() for n, p in info["tokens"].items()}
        # mac has said it's there, so `--node mac` has a machine to send jobs to
        httpx.post(info["server"] + "/api/agent/heartbeat", json={"info": {"hostname": "mac"}},
                   headers={"Authorization": f"Bearer {tok['mac']}"}, timeout=10).raise_for_status()
        rust = Machine(scratch / "rust", [str(Path(a.bin).resolve())], info["server"], tok["localnode"], tok["james"])
        py = Machine(scratch / "py", [sys.executable, "-m", "messageboard.cli"], info["server"], tok["localnode"],
                     tok["james"])

        def both(*args: str, prep=None) -> tuple[int, str, str]:
            for m in (rust, py):
                if prep:
                    prep(m)
            r, p = rust.run(list(args)), py.run(list(args))
            mark = "ok  " if r == p else "DIFF"
            print(f"{mark} pointman {' '.join(args)}  (exit {r[0]})")
            if r != p:
                failures.append(args)
                print(f"     rust:   {r}\n     python: {p}")
            return r

        both("list")
        both("add", "blender")
        both("list")
        both("upgrade", "blender", prep=lambda m: m.older("blender", "0.0.9"))
        both("list")
        both("upgrade", "blender")
        both("add", "blender>=0.1,<1")
        both("upgrade")
        both("add", "blender@latest")
        both("add", "blender>=9")
        both("upgrade", "blender>=0.1")
        both("add", "Blender")
        both("add", str(FIXTURES / "resolve"))
        both("list")
        both("upgrade")
        both("upgrade", "nope")
        both("list", "--all")
        both("list", "--node", "mac")
        both("list", "--node", "studio")
        both("add", "blender==0.1.0", "--node", "mac")
        both("remove", "blender", "--node", "mac")
        both("upgrade", "--node", "mac")
        both("add", "github")
        both("agent", "scene")
        both("agent", "scene", "frob")
        both("remove", "blender")
        both("remove", "blender")
        both("remove", "resolve")
        both("list")
        rf, pf = rust.files(), py.files()
        if rf != pf:
            failures.append(("files",))
            for k in sorted(set(rf) | set(pf)):
                if rf.get(k) != pf.get(k):
                    print(f"DIFF {k}\n     rust:   {rf.get(k)!r}\n     python: {pf.get(k)!r}")
        else:
            print(f"ok   the two machines' files ({len(rf)})")
        for m in (rust, py):
            ran = sorted(p.name for p in m.root.glob("*.ran"))
            if ran:
                failures.append(("ran", m.root.name, *ran))
                print(f"DIFF {m.root.name} ran {ran}")
    finally:
        core.stop()
        if not a.keep:
            shutil.rmtree(scratch, ignore_errors=True)
    print(f"\n{'all the same' if not failures else f'{len(failures)} differ'}")
    sys.exit(1 if failures else 0)


if __name__ == "__main__":
    main()
