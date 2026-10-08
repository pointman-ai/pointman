"""The Python `pointman`: core's own commands (MB-328 part 3). A node's commands and the board's verbs
are the Rust `pointman`'s (node/src/cli/), which hands these on to this one.

    pointman serve | token          the server, and its tokens (where its data is, or as you)
    pointman core serve | token | backup | db | storage | setup-local   the same, for core's admins
    pointman core ext add|list|remove   the workspace's catalogue of extensions
    pointman pair                   a QR code to connect the iPhone app (with --data, or a local core)
    pointman launchd install        the server's background job on this Mac
    pointman node service install --server   the same, as the Rust `pointman` passes it on
    pointman projects check FILE    check a project file without a server
"""

import argparse
import os
import re
import subprocess
import sys
import time
from pathlib import Path
from urllib.parse import quote

DEFAULT_PORT = 8787


# ---------------------------------------------------------------- server side


def _data_dir(args) -> Path:
    from .server.app import default_data_dir

    return Path(args.data).expanduser() if getattr(args, "data", None) else default_data_dir()


def create_token(data_dir: Path, name: str, role: str, member: str | None = None) -> str:
    """A new token for `member` (a handle; default: the Mac for daemon tokens, you otherwise)."""
    return LocalAdmin(data_dir).create_token(name, role, member)


class LocalAdmin:
    """Tokens straight in the database (where the server runs, or with --data)."""

    def __init__(self, data_dir: Path):
        from .server import db

        db.init(data_dir / "board.db")
        self.conn = db.connect(data_dir / "board.db")

    def _do(self, fn, *a, **kw):
        from .server import admin

        try:
            return fn(self.conn, *a, **kw)
        except admin.AdminError as e:
            raise SystemExit(str(e)) from e

    def create_token(self, name, role, member=None) -> str:
        from .server import admin

        return self._do(admin.create_token, name, role, member)

    def tokens(self) -> list[dict]:
        from .server import admin

        return self._do(admin.list_tokens)

    def revoke_token(self, name) -> int:
        from .server import admin

        return self._do(admin.revoke_token, name)


class RemoteAdmin:
    """The same, through the server's admin API (the server runs elsewhere, e.g. Hetzner)."""

    def __init__(self, server: str, token: str, http=None):
        import httpx

        self.http = http or httpx.Client(base_url=server.rstrip("/"), timeout=30,
                                         headers={"Authorization": f"Bearer {token}"})

    def _do(self, method, url, **kw):
        r = self.http.request(method, url, **kw)
        if r.status_code >= 400:
            try:
                j = r.json()
                detail = (j.get("error") or {}).get("message") or j.get("detail")
            except ValueError:
                detail = r.text[:200]
            raise SystemExit(f"server: {detail}")
        return r.json() if r.content else None

    def _ws(self) -> str:
        """The workspace these commands act on: the admin token's person's first."""
        if not getattr(self, "_workspace", None):
            spaces = self._do("GET", "/v1/me")["workspaces"]
            if not spaces:
                raise SystemExit("server: this token's person isn't in a workspace")
            self._workspace = spaces[0]["id"]
        return self._workspace

    def create_token(self, name, role, member=None):
        return self._do("POST", "/v1/admin/tokens", json={"name": name, "role": role, "member": member})["token"]

    def tokens(self):
        return self._do("GET", "/v1/admin/tokens")

    def revoke_token(self, name):
        return self._do("DELETE", f"/v1/admin/tokens/{quote(name)}")["revoked"]

    def extensions(self):
        return self._do("GET", f"/v1/workspaces/{self._ws()}/extensions")

    def add_extension(self, repo, tag=None):
        return self._do("POST", f"/v1/workspaces/{self._ws()}/extensions", json={"repo": repo, "tag": tag})

    def remove_extension(self, ext):
        return self._do("DELETE", f"/v1/workspaces/{self._ws()}/extensions/{quote(ext)}")


def admin_backend(args):
    """Where tokens are managed: this machine's database when the server runs here (or with --data),
    otherwise the server's admin API as you (person_token)."""
    from urllib.parse import urlparse

    from . import local

    if getattr(args, "data", None):
        return LocalAdmin(_data_dir(args))
    try:
        cfg = local.load()
    except SystemExit:
        return LocalAdmin(_data_dir(args))      # no agent here (e.g. inside the server's container)
    host = urlparse(cfg.server).hostname or ""
    if host in ("localhost", "127.0.0.1", "::1") or host.endswith(".local"):
        return LocalAdmin(_data_dir(args))
    return RemoteAdmin(cfg.server, person_token(cfg, f"The server runs at {cfg.server}: this"))


def board_url(args) -> str:
    """Where agents on this Mac reach the server."""
    if getattr(args, "url", None):
        return args.url.rstrip("/")
    from . import local

    try:
        return local.load().server
    except SystemExit:
        return f"http://localhost:{DEFAULT_PORT}"


def core_ext(admin, args) -> str:
    """`pointman core ext add <owner/pointman-id> [tag] | list | remove <id>` (MB-37): the workspace's catalogue
    of extensions. One from its own repo comes in through the GitHub App, and later releases follow by
    themselves; machines then install it with `pointman add <id>`."""
    if args.ext_action == "add":
        e = admin.add_extension(args.repo, args.tag)
        src = e["source"]
        return (f"{e['name']} {e['version']} is in the catalogue, from {src['repo']} {src['tag']} "
                f"({src['commit'][:7]}).\nIts later releases come in by themselves. On a machine: "
                f"pointman add {e['id']}")
    if args.ext_action == "remove":
        got = admin.remove_extension(args.id)
        return f"{got['removed']} is out of the catalogue ({got['versions']} version(s)); machines keep what they have"
    rows = []
    for e in admin.extensions():
        src = e.get("source")
        where = f"{src['repo']} {src['tag']} ({src['commit'][:7]})" if src else "core"
        on = ", ".join(n["machine"] or "?" for n in e.get("nodes") or [])
        rows.append(f"  {e['id']:<14} {e['version']:<10} {where}{'  on ' + on if on else ''}")
    return "\n".join(rows) or "  nothing yet"


def cmd_core(args) -> None:
    """`pointman core ext`: what's left under `pointman core` once its other verbs went to their old
    commands (main)."""
    from . import local

    cfg = local.load()
    if args.ext_action == "add" and sys.stderr.isatty():
        print("(`pointman core ext add` is now `pointman add`; the old name keeps working)", file=sys.stderr)
    print(core_ext(RemoteAdmin(cfg.server, person_token(cfg, "pointman core ext")), args))


def local_url(port: int) -> str:
    try:
        host = subprocess.run(["scutil", "--get", "LocalHostName"], capture_output=True, text=True, encoding="utf-8", errors="replace").stdout.strip()
    except FileNotFoundError:
        host = ""
    return f"http://{host}.local:{port}" if host else f"http://localhost:{port}"


def pairing_link(url: str, token: str, name: str | None = None) -> str:
    link = f"pointman://pair?url={quote(url, safe='')}&token={quote(token, safe='')}"
    return link + (f"&name={quote(name, safe='')}" if name else "")


def show_qr(link: str, png: Path | None = None) -> None:
    import qrcode

    qr = qrcode.QRCode(border=1)
    qr.add_data(link)
    qr.make(fit=True)
    qr.print_ascii(invert=True)
    if png:
        png.parent.mkdir(parents=True, exist_ok=True)
        qr.make_image(fill_color="black", back_color="white").save(png)
        print(f"(also saved to {png})")


def cmd_serve(args) -> None:
    import uvicorn

    from .server.app import create_app, create_moved_app

    if args.keep_awake and not args.moved_to:
        # the phone can only reach a local server while the Mac is awake (on power: -s)
        subprocess.Popen(["caffeinate", "-s", "-w", str(os.getpid())])
    app = create_moved_app(args.moved_to) if args.moved_to else create_app(_data_dir(args))
    uvicorn.run(app, host=args.host, port=args.port, log_level="info", proxy_headers=True,
                forwarded_allow_ips="*", timeout_keep_alive=30,
                ws_max_size=1 << 20)     # the stream's frames: refused on arrival past 1 MiB (stream.py)


def cmd_token(args) -> None:
    if args.action in ("keep", "forget"):
        return token_keychain(args.action)
    adm = admin_backend(args)
    if args.action == "create":
        token = adm.create_token(args.name, args.role, args.member)
        print(f"token {args.name!r} ({args.role}):\n  {token}")
        if args.role in ("viewer", "member") and args.url:
            link = pairing_link(args.url, token, args.name)
            print(f"\npairing link:\n  {link}\n")
            show_qr(link)
    elif args.action == "list":
        for r in adm.tokens():
            used = time.strftime("%Y-%m-%d %H:%M", time.localtime(r["last_used"])) if r["last_used"] else "never"
            print(f"{r['name']:20} @{r['handle'] or '?':<14} {r['role']:8} last used {used}")
    elif args.action == "revoke":
        print(f"revoked {adm.revoke_token(args.name)} token(s) named {args.name!r}")
    elif args.action == "device":
        # only where core's data is, never over the API: a token that could make itself a device would let
        # anything holding a person's token open terminals (pairing.py; security review 2026-10-07, B2)
        if not isinstance(adm, LocalAdmin):
            raise SystemExit("run it where core's data is (on core's host, or with --data): marking a device "
                             "can't be done over the API")
        from .server import pairing

        def when(t):
            return time.strftime("%Y-%m-%d %H:%M", time.localtime(t)) if t else "never"

        try:
            t = pairing.mark_device(adm.conn, args.name)
        except pairing.Ambiguous as e:
            lines = [f"  app_{m['id']:<6} @{m['handle'] or '?':<12} made {when(m['created_at'])}, last used "
                     f"{when(m['last_used'])}, {'paired from another app' if m['paired'] else 'made over the API or CLI'}"
                     f"{', a device already' if m['paired_at'] else ''}" for m in e.matches]
            raise SystemExit(f"{e}, as `pointman token device app_<id>`:\n" + "\n".join(lines)) from None
        except pairing.PairingError as e:
            raise SystemExit(str(e)) from None
        print(f"app_{t['id']} ({t['name']!r}, @{t['handle']}, last used {when(t['last_used'])}) is a device now: it "
              "opens terminals, answers sessions' questions and pairs other devices")


def token_keychain(action: str, read=None) -> None:
    """`pointman token keep`: your token into this Mac's Keychain, where macOS asks you before anything
    reads it (MB-270). It moves agent.toml's admin_token, if there is one, else asks for it. `forget`
    takes it out again."""
    from . import local

    if not local.available():
        raise SystemExit("the Keychain is on a Mac: elsewhere, commands that act as you ask for the token")
    path = local.CONFIG_PATH
    cfg = local.load(path)
    if action == "forget":
        print("taken out of the Keychain" if local.forget(cfg.server) else "there was no token in the Keychain")
        return
    token = cfg.admin_token
    if not token:
        import getpass

        token = (read or getpass.getpass)("Your Pointman token (it acts as you): ").strip()
    if not token:
        raise SystemExit("no token given")
    local.save(cfg.server, token)
    if cfg.admin_token:
        text = path.read_text(encoding="utf-8")
        kept = [line for line in text.splitlines(keepends=True) if not re.match(r"\s*admin_token\s*=", line)]
        path.write_text("".join(kept), encoding="utf-8")
        print(f"moved admin_token from {path} into the Keychain")
    else:
        print("kept in the Keychain")
    print("Commands that act as you now ask macOS first: click Allow when it's you, never Always Allow.")


def cmd_pair(args) -> None:
    adm = admin_backend(args)
    url = args.url or (board_url(args) if isinstance(adm, RemoteAdmin) else local_url(args.port))
    token = adm.create_token(args.name, "member")
    link = pairing_link(url, token, args.name)
    print(f"Scan with the iPhone camera (or in the app: Settings > Pair), server {url}\n")
    show_qr(link, _data_dir(args).parent / "pair.png" if isinstance(adm, LocalAdmin) else None)
    print(f"\nlink: {link}")


def cmd_backup(args) -> None:
    """Backups off the server (gtm, thread 2850 [3523]: since the move to Postgres on 5 Oct the dumps
    stayed on the box). The pg-backup service dumps core's database every 6 hours into /backups
    (deploy/docker-compose.yml); this copies each dump the bucket doesn't have yet to
    backups/<its name> and keeps the newest --keep there, with the media-link secret. The host's cron
    runs it every 6 hours (`docker compose exec board … backup --keep 60`). With no dumps to copy it
    fails, so cron says so."""
    from .server import storage

    data_dir = _data_dir(args)
    remote = storage.from_env(data_dir)
    if remote.kind != "s3":
        sys.exit("pointman backup copies to the bucket, so it needs MB_STORAGE=s3")
    dumps = sorted(p for p in Path(args.dumps).glob("mb-*.dump") if p.stat().st_size > 0)
    if not dumps:
        sys.exit(f"no dumps in {args.dumps}: is pg-backup running, with its volume mounted here?")
    have = set(remote.keys("backups/mb-"))
    # only the newest --keep: one pruned from the bucket isn't sent back while it's still on disk
    sent = [d for d in dumps[-args.keep:] if f"backups/{d.name}" not in have]
    for d in sent:                     # pg-backup renames a dump into place only once it's whole
        remote.put_key(f"backups/{d.name}", d)
    if (data_dir / "secret").exists():
        remote.put_key("backups/secret", data_dir / "secret")
    old = remote.keys("backups/mb-")[:-args.keep]
    for key in old:
        remote.delete_key(key)
    print(f"copied {len(sent)} dump(s) to the bucket" + (f" (newest {sent[-1].name}, "
                                                          f"{sent[-1].stat().st_size / 1e6:.1f} MB)" if sent else "")
          + (f"; removed {len(old)} older" if old else ""))


def cmd_db(args) -> None:
    """pointman core db migrate-to-postgres URL: the board's SQLite file into Postgres (docs/dev/postgres.md).
    It reads a snapshot of the file and never writes to it; the server can keep running, but posts
    made after the snapshot aren't copied, so stop it first for the real move."""
    from .server import pgcopy

    path = _data_dir(args) / "board.db"
    if not path.exists():
        sys.exit(f"no board at {path}")
    try:
        pgcopy.copy_board(path, args.url, replace=args.replace)
    except RuntimeError as e:
        sys.exit(f"stopped: {e}")
    print("Done. Run the server with MB_DATABASE_URL set to that URL to use it.")


def cmd_storage(args) -> None:
    """Copy local blobs into the S3 bucket set in the environment (after moving
    the data folder to the server and switching MB_STORAGE to s3), or
    report what's stored and what isn't referenced any more."""
    from .server import db, storage

    data_dir = _data_dir(args)
    conn = db.connect(data_dir / "board.db")
    rows = conn.execute("SELECT sha256, size, mime FROM blobs").fetchall()
    if args.action == "stats":
        total = sum(r["size"] for r in rows)
        orphans = conn.execute("SELECT COUNT(*) FROM blobs WHERE sha256 NOT IN (SELECT sha256 FROM files) AND sha256 NOT IN "
                               "(SELECT avatar_sha FROM members WHERE avatar_sha IS NOT NULL)").fetchone()[0]
        print(f"{len(rows)} blobs, {total / 1e9:.2f} GB, {orphans} unreferenced")
        return
    if args.action == "verify":
        store = storage.from_env(data_dir)
        have = store.stored() if store.kind == "s3" else None
        missing = [r["sha256"] for r in rows if not (r["sha256"] in have if have is not None else store.has(r["sha256"]))]
        print(f"{len(rows) - len(missing)} of {len(rows)} blobs present in {store.kind} storage")
        for sha in missing[:20]:
            print(f"  missing {sha}")
        if missing:
            sys.exit(1)
        return
    import time
    from concurrent.futures import ThreadPoolExecutor, as_completed

    local = storage.LocalStorage(data_dir / "blobs")
    remote = storage.from_env(data_dir, kind="s3")
    have = remote.stored()
    absent = [r for r in rows if r["sha256"] not in have]
    todo = [(r, p) for r in absent if (p := local.local_path(r["sha256"])) is not None]
    lost = len(absent) - len(todo)
    total = sum(p.stat().st_size for _, p in todo)
    print(f"{len(rows) - len(absent)} of {len(rows)} blobs already in the bucket; uploading {len(todo)} "
          f"({total / 1e9:.2f} GB) with {args.jobs} at a time")
    if lost:
        print(f"warning: {lost} blobs are in neither the bucket nor {local.root}")
    sent, done, failed, start = 0, 0, 0, time.monotonic()
    with ThreadPoolExecutor(args.jobs) as pool:
        jobs = {pool.submit(remote.upload, r["sha256"], p, r["mime"]): p for r, p in todo}
        for f in as_completed(jobs):
            try:
                f.result()
                done += 1
                sent += jobs[f].stat().st_size
            except Exception as e:  # keep going; a rerun picks up whatever failed
                failed += 1
                print(f"\n{jobs[f].name}: {e}")
            rate = sent / max(time.monotonic() - start, 1e-3)
            left = (total - sent) / rate / 60 if rate else 0
            print(f"\r{done}/{len(todo)} · {sent / 1e9:.2f}/{total / 1e9:.2f} GB · {rate / 1e6:.2f} MB/s · ~{left:.0f} min left ",
                  end="", flush=True)
    print(f"\nuploaded {done} blobs" + (f", {failed} failed (run it again)" if failed else "")
          + "; set MB_STORAGE=s3 and restart the server")


def _publish_root(args) -> Path:
    """agent.toml's `root`, the folder whose new work this machine publishes: asked for, never assumed."""
    root = args.root
    if root is None and sys.stdin.isatty():
        root = input("Which folder's work should this machine publish? ").strip()
    if not root:
        raise SystemExit("pass --root <folder>: the folder whose new work this machine publishes")
    path = Path(root).expanduser()
    if not path.is_dir():
        raise SystemExit(f"no folder at {path}")
    return path


def cmd_setup_local(args) -> None:
    """Local phase: the server runs on this Mac. Creates tokens, the agent config
    and a pairing code. Run once."""
    from . import local

    data_dir = _data_dir(args)
    url = local_url(args.port)
    if local.CONFIG_PATH.exists() and not args.force:
        raise SystemExit(f"{local.CONFIG_PATH} already exists (pass --force to redo setup)")
    root = _publish_root(args)
    agent_token = create_token(data_dir, os.uname().nodename.split(".")[0], "daemon")
    local.write_template(local.CONFIG_PATH, server=f"http://localhost:{args.port}", token=agent_token, root=root)
    print(f"server data: {data_dir}\nagent config: {local.CONFIG_PATH}\n")
    print("Next:\n  uv tool install --python 3.12 --with boto3 ~/Documents/message-board   # a copy launchd may run")
    print("  ~/.local/bin/pointman launchd install  # the server starts now and at login")
    print("  node/packaging/install-macos.sh  # the node (the Rust pointman), now and at login")
    print(f"  pointman pair --url {url}   # QR code for the phone\n")


# ---------------------------------------------------------------- launchd


def cmd_launchd(args) -> None:
    """The server's launchd job on this Mac (the local phase). The node's own service is the Rust
    `pointman`'s (`pointman node service install`, node/src/cli/setup.rs)."""
    from . import launchd

    if sys.platform != "darwin":
        raise SystemExit("launchd is the Mac's: elsewhere core runs in Docker (deploy/docker-compose.yml)")
    if args.action == "install":
        launchd.install(port=args.port, moved_to=args.moved_to)
    else:
        launchd.uninstall()


def node_service(argv: list[str]) -> list[str]:
    """`pointman node service install|remove` with the server's options (--server, --port, --moved-to),
    which the Rust `pointman` passes on (node/src/cli/setup.rs's argv): `launchd install|uninstall`. With
    none, it's the node's own service, which is the Rust `pointman`'s."""
    action = argv[2] if len(argv) > 2 else "install"
    rest = argv[3:]
    if action in ("-h", "--help"):
        return ["launchd", "--help"]
    if action not in ("install", "remove"):
        raise SystemExit("pointman node service install | remove")
    if not any(a in ("-h", "--help", "--server", "--port", "--moved-to") or a.startswith(("--port=", "--moved-to="))
               for a in rest):
        raise SystemExit("this machine's node service is the Rust pointman's: `pointman node service "
                         f"{action}` there. Here, the server's job: pointman node service {action} --server")
    return ["launchd", "install" if action == "install" else "uninstall", *rest]


# ---------------------------------------------------------------- projects


# the first line of an exported file: which project (or the workspace) and revision it is (the Rust
# `pointman projects export` writes it, and `apply` sends it back)
_REVISION_LINE = re.compile(r"^# (?:pointman|mb): ([A-Z][A-Z0-9]{1,9}|workspace) revision (\d+)\b.*\n?")


def cmd_projects(args) -> None:
    """`pointman projects check FILE…` (docs/dev/projects.md): a project file, or the workspace's
    projects.toml, checked without a server (CI, pre-commit). Export, apply and list are the Rust
    `pointman`'s, which passes check on to this one."""
    from . import projects as syntax

    failed = False
    for path in args.files:
        text = Path(path).read_text()
        head = _REVISION_LINE.match(text)
        try:
            if Path(path).name == "projects.toml":
                syntax.parse_workspace(text)
            else:
                syntax.parse_project(text[head.end():] if head else text)
            print(f"{path}: ok")
        except syntax.ProjectFileError as e:
            failed = True
            for p in e.problems:
                print(f"{path}:{p.line + (1 if head else 0)}:{p.column}: {p.message}")
    raise SystemExit(1 if failed else 0)


def person_token(cfg, what: str) -> str:
    """Your token, for the commands that act as you (MB-270; James, thread 2800 [3968]): on a Mac, from the
    Keychain, where macOS asks you each time (`pointman token keep` puts it there); elsewhere, asked for
    and not kept. agent.toml's `admin_token` still works, but any agent here can read it."""
    from . import local

    if cfg.admin_token:
        print("agent.toml's admin_token can be read by any agent here: `pointman token keep` moves it into the "
              "Keychain", file=sys.stderr)
        return cfg.admin_token
    if local.available():
        token = local.read(cfg.server)
        if token:
            return token
        raise SystemExit(f"{what} acts as you: keep your token in the Keychain with `pointman token keep` "
                         "(or click Allow when macOS asks)")
    if sys.stdin.isatty():
        import getpass

        token = getpass.getpass(f"{what} acts as you. Your Pointman token (not kept): ").strip()
        if token:
            return token
    raise SystemExit(f"{what} acts as you: run it in a terminal and give your token when asked")


# ---------------------------------------------------------------- main


# MB-113 (James, thread 2255 [2789]): nouns first. `pointman core …` is the server; these verbs are the
# old commands under their new home, and the old names keep working (and say their new name in a terminal)
NEW_HOMES = {
    "core": {"serve": (["serve"], "run the server"),
             "token": (["token"], "access tokens: create, list, revoke, device"),
             "backup": (["backup"], "snapshot the database into the bucket"),
             "db": (["db"], "the database"),
             "storage": (["storage"], "blob storage: stats, verify, push-s3"),
             "setup-local": (["setup-local"], "one-time setup with the server on this Mac")},
}
OLD_NAMES = {"serve": "pointman core serve", "token": "pointman core token", "backup": "pointman core backup",
             "db": "pointman core db", "storage": "pointman core storage", "setup-local": "pointman core setup-local"}


PROG = "pointman"


def main(argv: list[str] | None = None) -> None:
    argv = list(sys.argv[1:] if argv is None else argv)
    if argv[:2] == ["node", "service"]:
        argv = node_service(argv)
    if len(argv) >= 2 and argv[0] in NEW_HOMES and argv[1] in NEW_HOMES[argv[0]]:
        argv = NEW_HOMES[argv[0]][argv[1]][0] + argv[2:]          # the old command, under its new name
    elif argv and argv[0] in OLD_NAMES and sys.stderr.isatty():
        print(f"(`{PROG} {argv[0]}` is now `{OLD_NAMES[argv[0]]}`; the old name keeps working)", file=sys.stderr)
    p = argparse.ArgumentParser(prog="pointman", description=__doc__,
                                formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = p.add_subparsers(dest="command", required=True)

    s = sub.add_parser("serve", help="run the review server")
    s.add_argument("--host", default="0.0.0.0")
    s.add_argument("--port", type=int, default=int(os.environ.get("PORT", DEFAULT_PORT)))
    s.add_argument("--data", help="data folder (default ~/Library/Application Support/message-board/server or $MB_DATA)")
    s.add_argument("--keep-awake", action="store_true", help="stop the Mac idle-sleeping while on power")
    s.add_argument("--moved-to", metavar="URL",
                   help="the board moved there: answer every request with its new address (the app follows)")
    s.set_defaults(func=cmd_serve)

    t = sub.add_parser("token", help="manage access tokens (run where the server's data is)")
    t.add_argument("action", choices=["create", "list", "revoke", "keep", "forget", "device"],
                   help="keep: your token into this Mac's Keychain, behind a prompt (moves agent.toml's admin_token); "
                        "forget: out of it; device: mark a person's app token (its name, or app_<id> when names "
                        "repeat) as a device's, for terminals; only where core's data is")
    t.add_argument("name", nargs="?", default="iphone")
    t.add_argument("--role", choices=["member", "reader", "projects", "daemon", "admin", "viewer", "agent"],
                   default="member", help="reader: a member's token that only reads (GET and HEAD); projects: one that "
                                          "only reads and applies the workspace and project files")
    t.add_argument("--member", help="whose token it is (a handle; default: you, or the Mac for daemon tokens)")
    t.add_argument("--url", help="server URL, to print a pairing QR code for viewer tokens")
    t.add_argument("--data")
    t.set_defaults(func=cmd_token)

    pr = sub.add_parser("pair", help="create a phone token and show its QR code (where core's data is: --data, or "
                                     "a core on this Mac)")
    pr.add_argument("--url", help=f"URL the phone uses (default http://<this mac>.local:{DEFAULT_PORT})")
    pr.add_argument("--name", default="iphone")
    pr.add_argument("--port", type=int, default=DEFAULT_PORT)
    pr.add_argument("--data")
    pr.set_defaults(func=cmd_pair)

    pj = sub.add_parser("projects", help="check project files without a server (export, apply and list are the "
                                         "Rust pointman's)")
    pj.add_argument("action", choices=["check"])
    pj.add_argument("files", nargs="+", help="files to check (projects.toml is the workspace file)")
    pj.set_defaults(func=cmd_projects)

    no = sub.add_parser("node", help="node service install|remove --server: the server's background job (the "
                                     "node's own is the Rust pointman's)")
    nosub = no.add_subparsers(dest="action", required=True)
    nosub.add_parser("service", help="install | remove --server [--port N] [--moved-to URL]: as launchd", add_help=False)

    co = sub.add_parser("core", help="the server, for its admins: serve, tokens, backups (pointman core --help)")
    cosub = co.add_subparsers(dest="action", required=True)
    for verb, (old, what) in NEW_HOMES["core"].items():
        cosub.add_parser(verb, help=f"{what} (was `{' '.join(old)}`)", add_help=False)
    ce = cosub.add_parser("ext", help="the workspace's catalogue of extensions: those from their own repos")
    cesub = ce.add_subparsers(dest="ext_action", required=True)
    cea = cesub.add_parser("add", help="add a repo's release: core fetches it through the GitHub App, and its "
                                       "later releases come in by themselves")
    cea.add_argument("repo", help="owner/pointman-<id>, e.g. pointman-ai/pointman-rota")
    cea.add_argument("tag", nargs="?", help="a release's tag; left out, its newest")
    cesub.add_parser("list", help="what the workspace's machines can install, where each comes from, who runs it")
    cer = cesub.add_parser("remove", help="take one from its own repo out of the catalogue")
    cer.add_argument("id")
    co.set_defaults(func=cmd_core)

    bk = sub.add_parser("backup", help="copy core's database dumps off the server, into the bucket (cron, every 6 h)")
    bk.add_argument("--data")
    bk.add_argument("--dumps", default="/backups", help="where pg-backup writes them (default /backups)")
    bk.add_argument("--keep", type=int, default=60, help="how many dumps the bucket keeps (60: 15 days)")
    bk.set_defaults(func=cmd_backup)

    dbp = sub.add_parser("db", help="the database: copy a SQLite board into Postgres")
    dsub = dbp.add_subparsers(dest="action", required=True)
    dm = dsub.add_parser("migrate-to-postgres", help="copy this board (its SQLite file) into an empty Postgres "
                                                     "database, ids and all, and check every row")
    dm.add_argument("url", help="postgresql://user:password@host/dbname")
    dm.add_argument("--data", help="the data folder with board.db (default: the server's)")
    dm.add_argument("--replace", action="store_true", help="empty the Postgres database first")
    dbp.set_defaults(func=cmd_db)

    so = sub.add_parser("storage", help="blob storage: stats, or copy local blobs to S3")
    so.add_argument("action", choices=["stats", "push-s3", "verify"])
    so.add_argument("--data")
    so.add_argument("--jobs", type=int, default=8, help="parallel uploads for push-s3")
    so.set_defaults(func=cmd_storage)

    sl = sub.add_parser("setup-local", help="one-time setup with the server on this Mac")
    sl.add_argument("--root", help="the folder whose new work this machine publishes (asked for if left out)")
    sl.add_argument("--port", type=int, default=DEFAULT_PORT)
    sl.add_argument("--data")
    sl.add_argument("--force", action="store_true")
    sl.set_defaults(func=cmd_setup_local)

    ld = sub.add_parser("launchd", help="run the server in the background at login (on this Mac)")
    ld.add_argument("action", choices=["install", "uninstall"])
    ld.add_argument("--server", action="store_true", help="(the server's is the only job now; kept for older commands)")
    ld.add_argument("--port", type=int, default=DEFAULT_PORT)
    ld.add_argument("--moved-to", metavar="URL",
                    help="run the local server only to point old clients at the board's new address")
    ld.set_defaults(func=cmd_launchd)

    args = p.parse_args(argv)
    args.func(args)


if __name__ == "__main__":
    main()
