"""dailies command line.

    dailies setup-local            one-time: local server + agent config + phone pairing code
    dailies serve                  run the review server
    dailies agent run              run the Mac agent (watch, publish, Resolve, notes)
    dailies push <path>...         publish files now (e.g. from a Claude session)
    dailies pair                   show a QR code to connect the iPhone app
    dailies token create|list|revoke
    dailies launchd install|uninstall
    dailies status
"""

import argparse
import logging
import os
import re
import secrets
import subprocess
import sys
import time
from pathlib import Path
from urllib.parse import quote

DEFAULT_PORT = 8787
LAUNCH_AGENTS = Path.home() / "Library" / "LaunchAgents"
LOG_DIR = Path.home() / "Library" / "Logs" / "dailies"


def parse_since(value: str | None) -> float | None:
    """'2d', '12h', '30m' or '0' -> seconds."""
    if not value:
        return None
    m = re.fullmatch(r"(\d+(?:\.\d+)?)([smhdw]?)", value.strip())
    if not m:
        raise argparse.ArgumentTypeError(f"can't read {value!r}; use e.g. 2d, 12h, 30m")
    return float(m.group(1)) * {"": 1, "s": 1, "m": 60, "h": 3600, "d": 86400, "w": 604800}[m.group(2)]


# ---------------------------------------------------------------- server side


def _data_dir(args) -> Path:
    from .server.app import default_data_dir

    return Path(args.data).expanduser() if getattr(args, "data", None) else default_data_dir()


def create_token(data_dir: Path, name: str, role: str) -> str:
    from .server import db
    from .server.app import hash_token

    db.init(data_dir / "dailies.db")
    token = f"dl_{secrets.token_urlsafe(24)}"
    conn = db.connect(data_dir / "dailies.db")
    conn.execute("INSERT INTO tokens (name, role, token_hash, created_at) VALUES (?, ?, ?, ?)",
                 (name, role, hash_token(token), time.time()))
    conn.close()
    return token


def local_url(port: int) -> str:
    try:
        host = subprocess.run(["scutil", "--get", "LocalHostName"], capture_output=True, text=True).stdout.strip()
    except FileNotFoundError:
        host = ""
    return f"http://{host}.local:{port}" if host else f"http://localhost:{port}"


def pairing_link(url: str, token: str, name: str | None = None) -> str:
    link = f"dailies://pair?url={quote(url, safe='')}&token={quote(token, safe='')}"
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

    from .server.app import create_app

    app = create_app(_data_dir(args))
    uvicorn.run(app, host=args.host, port=args.port, log_level="info", proxy_headers=True,
                forwarded_allow_ips="*", timeout_keep_alive=30)


def cmd_token(args) -> None:
    from .server import db

    data_dir = _data_dir(args)
    db.init(data_dir / "dailies.db")
    if args.action == "create":
        token = create_token(data_dir, args.name, args.role)
        print(f"token for {args.name} ({args.role}):\n  {token}")
        if args.role == "viewer" and args.url:
            link = pairing_link(args.url, token, args.name)
            print(f"\npairing link:\n  {link}\n")
            show_qr(link)
    elif args.action == "list":
        conn = db.connect(data_dir / "dailies.db")
        for r in conn.execute("SELECT name, role, created_at, last_used FROM tokens ORDER BY id"):
            used = time.strftime("%Y-%m-%d %H:%M", time.localtime(r["last_used"])) if r["last_used"] else "never"
            print(f"{r['name']:20} {r['role']:8} last used {used}")
    elif args.action == "revoke":
        conn = db.connect(data_dir / "dailies.db")
        n = conn.execute("DELETE FROM tokens WHERE name = ?", (args.name,)).rowcount
        print(f"revoked {n} token(s) named {args.name!r}")


def cmd_pair(args) -> None:
    url = args.url or local_url(args.port)
    token = create_token(_data_dir(args), args.name, "viewer")
    link = pairing_link(url, token, args.name)
    print(f"Scan with the iPhone camera (or in the app: Settings > Pair), server {url}\n")
    show_qr(link, _data_dir(args).parent / "pair.png")
    print(f"\nlink: {link}")


# ---------------------------------------------------------------- agent side


def cmd_agent(args) -> None:
    from .agent import config

    if args.action == "init":
        if config.CONFIG_PATH.exists() and not args.force:
            raise SystemExit(f"{config.CONFIG_PATH} exists; pass --force to overwrite")
        config.write_template(config.CONFIG_PATH, server=args.server, token=args.token,
                              root=Path(args.root).expanduser())
        print(f"wrote {config.CONFIG_PATH}")
        return
    from .agent.daemon import Agent

    logging.basicConfig(level=logging.DEBUG if args.verbose else logging.INFO,
                        format="%(asctime)s %(levelname)s %(message)s", datefmt="%H:%M:%S")
    logging.getLogger("httpx").setLevel(logging.WARNING)
    Agent(config.load(), since=parse_since(args.since)).run(once=args.once)


def cmd_push(args) -> None:
    from .agent import config
    from .agent.client import Client
    from .agent.config import kind_of
    from .agent.daemon import STATE_DIR
    from .agent.publisher import Publisher
    from .agent.state import State

    cfg = config.load()
    pub = Publisher(cfg, Client(cfg.server, cfg.token), State(STATE_DIR / "state.db"))
    root = cfg.root.resolve()
    targets = []
    for p in args.paths:
        path = Path(p).expanduser().resolve()
        if not path.is_relative_to(root):
            raise SystemExit(f"{p} isn't under {root}")
        if path.is_dir():
            targets += [f for f in sorted(path.rglob("*")) if f.is_file() and kind_of(f)
                        and not cfg.ignored(f.relative_to(root).as_posix())]
        else:
            targets.append(path)
    for path in targets:
        rel = path.relative_to(root).as_posix()
        last = [""]

        def report(stage, frac, rel=rel):
            line = f"  {stage}" + (f" {frac * 100:.0f}%" if frac is not None else "")
            if line != last[0]:
                last[0] = line
                print(f"\r{rel}: {line.strip():<24}", end="", flush=True)

        out = pub.publish_file(rel, caption=args.caption, by=args.by, report=report)
        note = " (unchanged)" if out.get("deduped") else ""
        print(f"\r{rel}: v{out['number']}{note} -> asset {out['asset_id']}".ljust(60))


def cmd_status(args) -> None:
    from .agent import config
    from .agent.client import Client

    cfg = config.load()
    s = Client(cfg.server, cfg.token).status()
    c = s["counts"]
    print(f"server {cfg.server}  v{s['server']['version']}  storage={s['server']['storage']}")
    print(f"  {c['assets']} assets, {c['versions']} versions, {c['stored_bytes'] / 1e9:.2f} GB, "
          f"{c['open_notes']} open notes, {c['open_requests']} open requests")
    for a in s["agents"]:
        ago = time.time() - a["last_seen"]
        info = a["info"]
        q = info.get("queue", {})
        print(f"agent {a['name']}: {'online' if a['online'] else 'offline'} ({ago:.0f}s ago), "
              f"{q.get('queued', 0)} queued, {q.get('waiting', 0)} settling, {q.get('failed', 0)} failed")
        for job in q.get("active", []):
            prog = f" {job['progress'] * 100:.0f}%" if job.get("progress") is not None else ""
            print(f"  working on {job['path']}: {job['stage']}{prog}")
        r = info.get("resolve") or {}
        if r.get("connected"):
            tl = (r.get("timeline") or {}).get("name")
            print(f"  Resolve: {r.get('project')} / {tl} on the {r.get('page')} page")
        else:
            print(f"  Resolve: {r.get('reason', 'not connected')}")


def cmd_storage(args) -> None:
    """Copy local blobs into the S3 bucket set in the environment (after moving
    the data folder to the server and switching DAILIES_STORAGE to s3), or
    report what's stored and what isn't referenced any more."""
    from .server import db, storage

    data_dir = _data_dir(args)
    conn = db.connect(data_dir / "dailies.db")
    rows = conn.execute("SELECT sha256, size, mime FROM blobs").fetchall()
    if args.action == "stats":
        total = sum(r["size"] for r in rows)
        orphans = conn.execute("SELECT COUNT(*) FROM blobs WHERE sha256 NOT IN (SELECT sha256 FROM files)").fetchone()[0]
        print(f"{len(rows)} blobs, {total / 1e9:.2f} GB, {orphans} unreferenced")
        return
    local = storage.LocalStorage(data_dir / "blobs")
    os.environ["DAILIES_STORAGE"] = "s3"
    remote = storage.from_env(data_dir)
    done = 0
    for i, r in enumerate(rows, 1):
        path = local.local_path(r["sha256"])
        if path is None or remote.has(r["sha256"]):
            continue
        tmp = path.with_suffix(".upload")
        import shutil

        shutil.copy2(path, tmp)
        remote.put_file(r["sha256"], tmp, r["mime"])
        done += 1
        print(f"\r{i}/{len(rows)} uploaded {done}", end="", flush=True)
    print(f"\nuploaded {done} blobs; set DAILIES_STORAGE=s3 and restart the server")


def cmd_setup_local(args) -> None:
    """Local phase: the server runs on this Mac. Creates tokens, the agent config
    and a pairing code. Run once."""
    from .agent import config

    data_dir = _data_dir(args)
    url = local_url(args.port)
    if config.CONFIG_PATH.exists() and not args.force:
        raise SystemExit(f"{config.CONFIG_PATH} already exists (pass --force to redo setup)")
    agent_token = create_token(data_dir, os.uname().nodename.split(".")[0], "agent")
    config.write_template(config.CONFIG_PATH, server=f"http://localhost:{args.port}", token=agent_token,
                          root=Path(args.root).expanduser())
    print(f"server data: {data_dir}\nagent config: {config.CONFIG_PATH}\n")
    print("Next:\n  dailies launchd install        # server + agent start now and at login")
    print(f"  dailies pair --url {url}   # QR code for the phone\n")


# ---------------------------------------------------------------- launchd


PLIST = """<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>{label}</string>
  <key>ProgramArguments</key>
  <array>{args}</array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>ThrottleInterval</key><integer>10</integer>
  <key>ProcessType</key><string>{process_type}</string>
  <key>EnvironmentVariables</key>
  <dict>
    <key>PATH</key><string>/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin</string>
    <key>PYTHONUNBUFFERED</key><string>1</string>
  </dict>
  <key>StandardOutPath</key><string>{log}</string>
  <key>StandardErrorPath</key><string>{log}</string>
</dict>
</plist>
"""


def _plist(label: str, argv: list[str], log: Path, process_type: str = "Standard") -> str:
    args = "".join(f"\n    <string>{a}</string>" for a in argv) + "\n  "
    return PLIST.format(label=label, args=args, log=log, process_type=process_type)


def cmd_launchd(args) -> None:
    exe = str(Path(sys.argv[0]).resolve()) if Path(sys.argv[0]).name == "dailies" else \
        str(Path(sys.executable).with_name("dailies"))
    services = []
    if args.server:
        # keep the Mac from idle-sleeping while it's the server (on power only: -s)
        services.append(("ai.aurelio.dailies.server",
                         ["/usr/bin/caffeinate", "-s", exe, "serve", "--port", str(args.port)], "Standard"))
    if args.agent:
        services.append(("ai.aurelio.dailies.agent", [exe, "agent", "run"], "Background"))
    LAUNCH_AGENTS.mkdir(parents=True, exist_ok=True)
    LOG_DIR.mkdir(parents=True, exist_ok=True)
    uid = os.getuid()
    for label, argv, ptype in services:
        path = LAUNCH_AGENTS / f"{label}.plist"
        subprocess.run(["launchctl", "bootout", f"gui/{uid}/{label}"], capture_output=True)
        if args.action == "install":
            path.write_text(_plist(label, argv, LOG_DIR / f"{label.rsplit('.', 1)[-1]}.log", ptype))
            r = subprocess.run(["launchctl", "bootstrap", f"gui/{uid}", str(path)], capture_output=True, text=True)
            print(f"{label}: {'started' if r.returncode == 0 else 'failed: ' + r.stderr.strip()}")
        else:
            path.unlink(missing_ok=True)
            print(f"{label}: removed")
    if args.action == "install":
        print(f"logs: {LOG_DIR}")


# ---------------------------------------------------------------- main


def main(argv: list[str] | None = None) -> None:
    p = argparse.ArgumentParser(prog="dailies", description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = p.add_subparsers(dest="command", required=True)

    s = sub.add_parser("serve", help="run the review server")
    s.add_argument("--host", default="0.0.0.0")
    s.add_argument("--port", type=int, default=int(os.environ.get("PORT", DEFAULT_PORT)))
    s.add_argument("--data", help="data folder (default ~/Library/Application Support/dailies/server or $DAILIES_DATA)")
    s.set_defaults(func=cmd_serve)

    t = sub.add_parser("token", help="manage access tokens (run where the server's data is)")
    t.add_argument("action", choices=["create", "list", "revoke"])
    t.add_argument("name", nargs="?", default="iphone")
    t.add_argument("--role", choices=["viewer", "agent", "admin"], default="viewer")
    t.add_argument("--url", help="server URL, to print a pairing QR code for viewer tokens")
    t.add_argument("--data")
    t.set_defaults(func=cmd_token)

    pr = sub.add_parser("pair", help="create a phone token and show its QR code")
    pr.add_argument("--url", help=f"URL the phone uses (default http://<this mac>.local:{DEFAULT_PORT})")
    pr.add_argument("--name", default="iphone")
    pr.add_argument("--port", type=int, default=DEFAULT_PORT)
    pr.add_argument("--data")
    pr.set_defaults(func=cmd_pair)

    a = sub.add_parser("agent", help="the Mac agent")
    a.add_argument("action", choices=["init", "run"])
    a.add_argument("--server")
    a.add_argument("--token")
    a.add_argument("--root", default="~/Documents/youtube")
    a.add_argument("--force", action="store_true")
    a.add_argument("--once", action="store_true", help="scan, publish what's pending, then exit")
    a.add_argument("--since", help="first run only: also publish files changed in this window (e.g. 2d)")
    a.add_argument("-v", "--verbose", action="store_true")
    a.set_defaults(func=cmd_agent)

    pu = sub.add_parser("push", help="publish files or folders now")
    pu.add_argument("paths", nargs="+")
    pu.add_argument("--caption", "-m", help="what to look at, shown with the item in the app")
    pu.add_argument("--by", help="who published it (e.g. claude)")
    pu.set_defaults(func=cmd_push)

    st = sub.add_parser("status", help="server and agent status")
    st.set_defaults(func=cmd_status)

    so = sub.add_parser("storage", help="blob storage: stats, or copy local blobs to S3")
    so.add_argument("action", choices=["stats", "push-s3"])
    so.add_argument("--data")
    so.set_defaults(func=cmd_storage)

    sl = sub.add_parser("setup-local", help="one-time setup with the server on this Mac")
    sl.add_argument("--root", default="~/Documents/youtube")
    sl.add_argument("--port", type=int, default=DEFAULT_PORT)
    sl.add_argument("--data")
    sl.add_argument("--force", action="store_true")
    sl.set_defaults(func=cmd_setup_local)

    ld = sub.add_parser("launchd", help="run the server and/or agent in the background at login")
    ld.add_argument("action", choices=["install", "uninstall"])
    ld.add_argument("--server", action="store_true", help="the local server (skip once it's on Hetzner)")
    ld.add_argument("--agent", action="store_true")
    ld.add_argument("--port", type=int, default=DEFAULT_PORT)
    ld.set_defaults(func=cmd_launchd)

    args = p.parse_args(argv)
    if args.command == "launchd" and not (args.server or args.agent):
        args.server = args.agent = True
    args.func(args)


if __name__ == "__main__":
    main()
