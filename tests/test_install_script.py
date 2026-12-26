"""What node/packaging/install.sh says when it's done: the first command to try, and how `pointman` gets on the PATH.
The script itself runs, with release-files.sh's fill, against a release on localhost whose node only writes down how
it was called."""

import functools
import hashlib
import http.server
import io
import os
import platform
import subprocess
import tarfile
import threading
from pathlib import Path

import pytest

SCRIPT = Path(__file__).resolve().parent.parent / "node/packaging/install.sh"
BUILDS = {("Linux", "x86_64"): "linux-x86_64", ("Darwin", "arm64"): "macos-arm64"}
BUILD = BUILDS.get((platform.system(), platform.machine()))
UBUNTU = 'if [ -d "$HOME/.local/bin" ] ; then\n    PATH="$HOME/.local/bin:$PATH"\nfi\n'

pytestmark = pytest.mark.skipif(BUILD is None, reason="install.sh has no build for this machine")


class Quiet(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *_):
        pass


@pytest.fixture
def install(tmp_path):
    release, home = tmp_path / "release", tmp_path / "home"
    release.mkdir()
    home.mkdir()
    node = b'#!/bin/sh\necho "$@" >> "$HOME/called"\n'
    entry = tarfile.TarInfo("pointman")
    entry.size, entry.mode = len(node), 0o755
    tarball = release / f"pointman-9.9.9-{BUILD}.tar.gz"
    with tarfile.open(tarball, "w:gz") as tar:
        tar.addfile(entry, io.BytesIO(node))
    text = SCRIPT.read_text().replace("@VERSION@", "9.9.9")
    for name in ("@SHA256_MACOS_ARM64@", "@SHA256_LINUX_X86_64@"):
        text = text.replace(name, hashlib.sha256(tarball.read_bytes()).hexdigest())
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Quiet, directory=release))
    threading.Thread(target=server.serve_forever, daemon=True).start()

    def run(*, shell="/bin/bash", path=os.environ["PATH"], **env):
        env = {"HOME": str(home), "SHELL": shell, "PATH": path,
               "POINTMAN_RELEASES": f"http://127.0.0.1:{server.server_port}", **env}
        r = subprocess.run(["/bin/sh"], input=text, env=env, capture_output=True, text=True, timeout=60, check=False)
        assert r.returncode == 0, r.stderr
        return r.stdout

    yield home, run
    server.shutdown()
    server.server_close()


def test_it_ends_with_the_first_command_to_try_and_that_command_runs(install):
    home, run = install
    last = run().splitlines()[-1].strip()
    assert last == f'{home}/.local/bin/pointman post ch_1 "Hello"'
    subprocess.run(["/bin/sh", "-c", last], env={"HOME": str(home)}, check=True, timeout=60)
    assert (home / "called").read_text().splitlines() == [f"up --root {home}/pointman", "post ch_1 Hello"]


@pytest.mark.parametrize(("shell", "files", "next_login"), [
    ("/bin/bash", {".profile": UBUNTU}, True),
    ("/bin/bash", {".profile": "# PATH=$HOME/.local/bin:$PATH\n"}, False),      # only a comment
    ("/bin/bash", {".profile": UBUNTU, ".bash_profile": ""}, False),            # bash reads this one instead
    ("/bin/bash", {}, False),
    ("/bin/zsh", {".profile": UBUNTU}, False),                                  # zsh doesn't read ~/.profile
])
def test_a_new_login_is_promised_only_where_it_puts_pointman_on_the_path(install, shell, files, next_login):
    home, run = install
    for name, text in files.items():
        (home / name).write_text(text)
    said = run(shell=shell)
    assert ("is on your PATH from your next login" in said) is next_login, said
    assert (f"add {home}/.local/bin to your PATH" in said) is not next_login, said
    assert f'  export PATH="{home}/.local/bin:$PATH"\n' in said


def test_nothing_about_the_path_when_it_is_there_already(install):
    home, run = install
    assert "PATH" not in run(path=f"{home}/.local/bin:{os.environ['PATH']}")


def test_the_node_alone_has_no_board_to_post_on(install):
    home, run = install
    said = run(POINTMAN_NODE_ONLY="1")
    assert said.splitlines()[-1].strip() == f"{home}/.local/bin/pointman join '<link>'"
    assert "ch_1" not in said and not (home / "called").exists()
