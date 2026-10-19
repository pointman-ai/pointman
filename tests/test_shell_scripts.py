"""Every shell script in the repo parses, with the shell its first line names (`sh -n`, `bash -n`, `zsh -n`). A script
that doesn't parse stops before its first command, which for a deploy script is found only when it's run: an
apostrophe in a `${3:?the cloud's URL}` usage word opened a quote, twice (0805c383, then c2a27c54), and sin1's access
URL was switched by hand (shipwright, thread 13661)."""

import shutil
import subprocess
from pathlib import Path

import pytest

REPO = Path(__file__).resolve().parent.parent


def scripts() -> list[str]:
    out = subprocess.run(["git", "ls-files", "-z", "--", "*.sh"], cwd=REPO, capture_output=True, check=True)
    return sorted(p for p in out.stdout.decode().split("\0") if p)


def shell_of(path: Path) -> str:
    first = path.read_text(errors="replace").split("\n", 1)[0]
    return next((s for s in ("bash", "zsh") if first.startswith("#!") and s in first), "sh")


def test_there_are_scripts_to_check():
    assert "deploy/relay/provision.sh" in scripts()


@pytest.mark.parametrize("script", scripts())
def test_it_parses(script):
    shell = shell_of(REPO / script)
    if shutil.which(shell) is None:
        pytest.skip(f"no {shell} on this machine")
    r = subprocess.run([shell, "-n", script], cwd=REPO, capture_output=True, text=True, timeout=30, check=False)
    assert r.returncode == 0, f"{shell} -n {script}: {r.stderr.strip()}"
