"""The Rust node's uploads and publishing (src/files.rs) end to end against a real local core
(scripts/local_core.py), twice: once keeping files itself (chunks over HTTP to core), once with a
bucket (--s3: a fake one, moto, so parts go straight to presigned URLs, as production's go to Hetzner).

Each time files.rs's ignored test publishes a 50 MB file and a small one as one asset through a real
stream, then uploads the 50 MB one again. This script then reads the asset back as a person would,
downloads both files and checks their bytes, and checks the second upload sent nothing.
Never touches the production core or any real token.

    PYTHONDONTWRITEBYTECODE=1 ../.venv/bin/python scripts/e2e_files.py
"""

from __future__ import annotations

import hashlib
import json
import os
import signal
import subprocess
import sys
import tempfile
from pathlib import Path

import httpx

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from e2e_local_core import NODE_DIR, free_port, wait_until  # noqa: E402

TEST = "files::tests::e2e_uploads_and_publishes_to_a_local_core"


def run(scratch: Path, s3: bool) -> dict:
    data, port = scratch / ("core-s3" if s3 else "core-local"), free_port()
    env = {k: v for k, v in os.environ.items() if not k.startswith(("MB_", "DAILIES_"))}
    env["PYTHONDONTWRITEBYTECODE"] = "1"
    log = open(scratch / f"{data.name}.log", "a")
    core = subprocess.Popen([sys.executable, str(HERE / "local_core.py"), "--dir", str(data), "--port", str(port),
                             "--log-level", "info", *(["--s3"] if s3 else [])],
                            stdout=subprocess.PIPE, stderr=log, env=env, text=True)
    try:
        info = json.loads(core.stdout.readline())
        server = info["server"]
        wait_until(lambda: httpx.get(server + "/", timeout=1).status_code < 500, 30, "core to start")
        out = scratch / f"{data.name}.json"
        test = subprocess.run([os.path.expanduser("~/.cargo/bin/cargo"), "test", "--release", "--bin", "pointman",
                               TEST, "--", "--ignored", "--exact"], cwd=NODE_DIR,
                              env={**env, "MB_FILES_E2E_SERVER": server, "MB_FILES_E2E_OUT": str(out),
                                   "MB_FILES_E2E_TOKEN_FILE": info["node_token_file"], "RUST_LOG": "info"},
                              capture_output=True, text=True)
        if test.returncode != 0:
            raise SystemExit(f"the Rust test failed:\n{test.stdout[-3000:]}\n{test.stderr[-3000:]}")
        got = json.loads(out.read_text())
        person = {"Authorization": "Bearer " + Path(info["person_token_file"]).read_text().strip()}
        web = httpx.Client(base_url=server, headers=person, timeout=60, follow_redirects=True)
        asset = web.get(f"/api/assets/{got['answer']['asset_id']}")
        asset.raise_for_status()
        files = {f["role"]: f for f in asset.json()["versions"][0]["files"]}
        for want in got["files"]:
            f = files[want["role"]]
            assert (f["sha256"], f["size"]) == (want["sha256"], want["size"]), (f, want)
            body = web.get(f["url"])
            body.raise_for_status()
            assert hashlib.sha256(body.content).hexdigest() == want["sha256"], f"{want['role']}: bytes differ"
        assert got["again_progress"] == [1.0], got["again_progress"]       # core had it: nothing sent
        if s3:
            assert not list((data / "uploads").glob("*.part")), "parts went through core's disk"
        return {"mode": "bucket (moto)" if s3 else "core keeps files", "asset": got["answer"],
                "roles": sorted(files), "publish_s": round(got["publish_s"], 2), "again_s": round(got["again_s"], 3)}
    finally:
        core.send_signal(signal.SIGTERM)
        try:
            core.wait(15)
        except subprocess.TimeoutExpired:
            core.kill()


def main() -> None:
    with tempfile.TemporaryDirectory(prefix="mb-files-e2e-") as scratch:
        for s3 in (False, True):
            print(json.dumps(run(Path(scratch), s3)), flush=True)
    print("ok")


if __name__ == "__main__":
    main()
