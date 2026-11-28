"""The Rust node's calls to core (node/src/), made directly, for core's tests of what a node asks of it:
uploads and publishes as files.rs makes them, extension packages as `pointman add` and the apps' install
fetch them (cli/extensions.rs), and jobs as they come down the stream and are reported (jobs.rs). JSON
calls go to /v1/node/…; what carries bytes goes over HTTPS with the node's token, as the Rust node's do."""

from __future__ import annotations

import hashlib
import io
import os
import platform
import sys
import tarfile
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from pathlib import Path

import httpx

from messageboard.extensions.manifest import Manifest, load
from tests.stream_wire import opened

# which build of a compiled extension runs here, as a manifest names it: macos-arm64…
OS = {"darwin": "macos", "linux": "linux", "win32": "windows"}.get(sys.platform, sys.platform)
ARCH = {"aarch64": "arm64", "amd64": "x86_64"}.get(platform.machine().lower(), platform.machine().lower())
BUILD = f"{OS}-{ARCH}"

SMALL = 8 << 20          # files.rs: up to this, one PUT to core
PART_SIZE = 8 << 20      # the part size the node asks for
CHUNK = 8 << 20          # core's own chunks, when it has no bucket


class CoreError(Exception):
    """Core refused, or a node would: what it said."""


def upload(c, headers, path: Path, mime: str | None = None, *, small: int = SMALL, part_size: int = PART_SIZE,
           parallel: int = 4, progress=lambda f: None) -> str:
    """files.rs's `upload`: one PUT up to `small` (`/v1/node/blobs/{sha}`); else core is asked first
    (`POST /v1/node/uploads`), so bytes it has are never sent again, then the parts it's missing go to
    its bucket's presigned URLs side by side (mode s3), or chunks to core itself, and it's completed.
    `c` is a TestClient on core."""
    data = Path(path).read_bytes()
    sha, size = hashlib.sha256(data).hexdigest(), len(data)
    if size <= small:
        r = c.put(f"/v1/node/blobs/{sha}", params={"mime": mime} if mime else None, content=data, headers=headers)
        if r.status_code >= 300:
            raise CoreError(f"upload {Path(path).name} -> {r.status_code}: {r.text[:200]}")
        progress(1.0)
        return sha
    ask = {"sha256": sha, "size": size, "mime": mime, "direct": True, "part_size": part_size}
    start = _json(c.post("/v1/node/uploads", json=ask, headers=headers))
    if start.get("exists"):
        progress(1.0)
        return sha
    if start["mode"] == "s3":
        part = start["part_size"]
        sent = start.get("received") or 0
        progress(sent / size)

        def put(p):
            offset = (p["number"] - 1) * part
            r = httpx.put(p["url"], content=data[offset:offset + part], timeout=60)
            if r.status_code >= 300:
                raise CoreError(f"part {p['number']} -> {r.status_code}")
            return min(part, size - offset)

        with ThreadPoolExecutor(parallel) as pool:
            for n in pool.map(put, start["parts"]):
                sent += n
                progress(sent / size)
    else:
        uid, offset = start["id"], start.get("received") or 0
        while offset < size:
            r = c.put(f"/v1/node/uploads/{uid}", params={"offset": offset}, content=data[offset:offset + CHUNK],
                      headers=headers)
            offset = _json(r)["received"]
            progress(offset / size)
    _json(c.post(f"/v1/node/uploads/{start['id']}/complete", headers=headers))
    progress(1.0)
    return sha


def publish(c, headers, body: dict) -> dict:
    """files.rs's `publish`: `body` is `/v1/node/publish`'s payload with each file's local path as
    `file`; each goes up once, its sha256 (and name and size) swapped in, then core is asked."""
    files = []
    for f in body["files"]:
        f = dict(f)
        if "file" in f:
            path = Path(f.pop("file"))
            f["sha256"] = upload(c, headers, path, f.get("mime"))
            f.setdefault("name", path.name)
            f.setdefault("size", path.stat().st_size)
        files.append(f)
    return _json(c.post("/v1/node/publish", json={**body, "files": files}, headers=headers))


def fetch_package(c, headers, ext_id: str, extensions_dir: Path, *, platform: str = BUILD,
                  version: str | None = None) -> tuple[Manifest, Path]:
    """cli/extensions.rs's `install_for_node`: core's package for this machine's platform, its hash
    checked, unpacked into <extensions_dir>/<id>/<version>. Core's error (a compiled one with no
    build for this platform) is raised as its message."""
    ask = f"/v1/extensions/{ext_id}/package?platform={platform}" + (f"&version={version}" if version else "")
    r = c.get(ask, headers=headers)
    if r.status_code != 200:
        raise CoreError(r.json()["error"]["message"])
    if hashlib.sha256(r.content).hexdigest() != r.headers["x-mb-sha256"]:
        raise CoreError("the package doesn't match its hash; not installed")
    dest = Path(extensions_dir) / ext_id / r.headers["x-mb-version"]
    dest.mkdir(parents=True)
    with tarfile.open(fileobj=io.BytesIO(r.content), mode="r:gz") as tar:
        tar.extractall(dest, filter="data")         # a compiled one's executables stay executable
    got = load(dest)
    if got.binary:
        assert os.access(dest / got.run.command[0], os.X_OK), f"{got.run.command[0]} isn't executable"
    return got, dest


class StreamNode:
    """A node on the stream (docs/dev/stream.md): jobs come down as commands, and its calls to core are
    core's own API carried over it."""

    def __init__(self, ws):
        self.ws, self.ids = ws, 0
        self.commands: list[dict] = []
        self.replies: dict[int, dict] = {}

    def _read(self) -> None:
        m = self.ws.receive_json()
        if m["t"] == "command":
            self.commands.append(m)
        elif m["t"] == "reply":
            self.replies[m["id"]] = m

    def command(self) -> dict:
        """The next job core sends."""
        while not self.commands:
            self._read()
        return self.commands.pop(0)

    def call(self, method: str, path: str, body: dict | None = None) -> dict:
        """A call to core over the stream: its reply ({"status", "body"})."""
        self.ids += 1
        n = self.ids
        self.ws.send_json({"t": "call", "id": n, "method": method, "path": path,
                           **({"body": body} if body is not None else {})})
        while n not in self.replies:
            self._read()
        return self.replies.pop(n)

    def report(self, rid: int, status: str, message: str, result: dict | None = None) -> dict:
        """jobs.rs's report of a job's end: `PATCH /v1/node/requests/{id}`."""
        body = {"status": status, "message": message, **({"result": result} if result is not None else {})}
        if status == "done":
            body["progress"] = 100
        r = self.call("PATCH", f"/v1/node/requests/{rid}", body)
        assert r["status"] == 200, r
        return r["body"]


@contextmanager
def stream_node(c, headers, *, node: str, machine: str, kinds: list[str], extensions: list[dict] | None = None,
                harnesses: list[dict] | None = None):
    """The node's stream, open (core runs with MB_STREAM=1), after its hello (with the extensions it runs, and the
    harnesses it has, as a protocol-2 node always says: by default both of core's, fake_waker.HARNESSES)."""
    from tests.fake_waker import HARNESSES

    said = harnesses if harnesses is not None else [{"id": n, "version": "", "how": "cask"} for n in HARNESSES]
    with opened(c, headers) as ws:
        ws.send_json({"t": "hello", "protocol": 2, "node": node, "machine": machine, "version": "0.1.0",
                      "kinds": kinds, "extensions": extensions or [], "harnesses": said})
        welcome = ws.receive_json()
        assert welcome["t"] == "welcome", welcome
        yield StreamNode(ws)


def _json(r) -> dict:
    if r.status_code >= 300:
        raise CoreError(f"{r.request.method} {r.request.url.path} -> {r.status_code}: {r.text[:300]}")
    return r.json()
