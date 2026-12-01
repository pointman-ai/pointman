"""The suite's `core` setting (both_cores.py), with a small Python server standing in for the Rust core's binary; and
what both cores share with it: the job kinds core takes itself, and the header that says which core answered."""

import json
import sys
from pathlib import Path

from messageboard.server import app as core_app
from messageboard.server import db
from tests import both_cores
from tests.test_board import env  # noqa: F401  (env is a fixture)

REPO = Path(__file__).resolve().parents[1]
STUB = '''
import json, sys
from http.server import BaseHTTPRequestHandler, HTTPServer

URL = sys.argv[sys.argv.index("--database-url") + 1]
assert sys.argv[sys.argv.index("--listen") + 1] == "127.0.0.1:0"


class Rust(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/v1/_core/calls":
            body = {"core": "rust", "calls": ["pointman.v1.ConfigService.GetConfig"]}
        elif self.path.startswith("/v1/me/config"):
            body = {"database_url": URL, "authorization": self.headers.get("authorization", ""), "path": self.path}
        else:
            self.send_error(404)
            return
        data = json.dumps(body).encode()
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("x-pointman-core", "rust")
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def log_message(self, *a):
        pass


server = HTTPServer(("127.0.0.1", 0), Rust)
print(f"listening http://127.0.0.1:{server.server_port}", flush=True)
server.serve_forever()
'''


def stub(folder: Path) -> str:
    (folder / "core_rs_stub.py").write_text(STUB)
    binary = folder / "core-rs"
    binary.write_text(f'#!/bin/sh\nexec "{sys.executable}" "{folder / "core_rs_stub.py"}" "$@"\n')
    binary.chmod(0o755)
    return str(binary)


def test_the_calls_the_rust_core_answers_go_to_it_and_the_rest_stay_in_process(env, tmp_path):  # noqa: F811
    c, james = env["client"], env["james"]
    with both_cores.routed(stub(tmp_path)) as cores:
        r = c.get("/v1/me/config?layers=true", headers=james)       # GetConfig: the stub's, on this test's database
        assert r.status_code == 200 and r.headers["x-pointman-core"] == "rust"
        assert r.json() == {"database_url": db.postgres_url(env["data"] / "board.db"),
                            "authorization": james["Authorization"], "path": "/v1/me/config?layers=true"}
        r = c.patch("/v1/me/config", headers=james, json={"version": 0, "values": {"app.panes.agents": False}})
        assert r.status_code == 200 and r.headers["x-pointman-core"] == "python"      # UpdateConfig: not one of its
        assert c.get("/v1/me/themes", headers=james).headers["x-pointman-core"] == "python"
        (core,) = cores.values()
    assert core.process.poll() is not None                          # stopped as it closed
    assert c.get("/v1/me/config", headers=james).headers["x-pointman-core"] == "python"


def test_every_answer_says_the_python_core_answered_it(env):  # noqa: F811
    c, james = env["client"], env["james"]
    for r in (c.get("/v1/me/themes", headers=james), c.get("/v1/me/themes"), c.get("/no-such-page")):
        assert r.headers["x-pointman-core"] == "python", r.status_code


def test_core_reads_its_own_job_kinds_from_the_file_rust_reads():
    kinds = json.loads((REPO / "src/messageboard/server/request_kinds.json").read_text())
    assert isinstance(kinds, list) and core_app.REQUEST_KINDS == set(kinds) and "node_ping" in kinds
