"""Background services with launchd, and the macOS privacy rules around them.

macOS doesn't let background jobs read ~/Documents unless the user allows it.
So:
- the server runs from a `uv tool install` copy of message-board (outside Documents)
  and keeps its data in ~/Library/Application Support: no permission needed;
- the agent must read ~/Documents/youtube, so it's started by a tiny signed
  helper app, ~/Applications/Dailies Agent.app. macOS asks once whether
  "Dailies Agent" may access the Documents folder (or you add it under
  Privacy & Security > Full Disk Access), instead of asking about Python.
"""

import os
import plistlib
import subprocess
import sys
import time
from pathlib import Path

LAUNCH_AGENTS = Path.home() / "Library" / "LaunchAgents"
LOG_DIR = Path.home() / "Library" / "Logs" / "message-board"
HELPER_APP = Path.home() / "Applications" / "Dailies Agent.app"
HELPER_ID = "ai.aurelio.dailies.agent-helper"

LAUNCHER_SWIFT = r'''
import Foundation

// Runs the Message Board Mac agent as a child process, so macOS privacy permissions
// (access to ~/Documents) belong to this app rather than to Python.
let args = Array(CommandLine.arguments.dropFirst())
guard !args.isEmpty else {
    FileHandle.standardError.write("usage: DailiesAgent <program> [args...]\n".data(using: .utf8)!)
    exit(64)
}
// touch the watched folder first, so a permission prompt names this app
if let root = ProcessInfo.processInfo.environment["DAILIES_ROOT"] {
    _ = try? FileManager.default.contentsOfDirectory(atPath: root)
}
let child = Process()
child.executableURL = URL(fileURLWithPath: args[0])
child.arguments = Array(args.dropFirst())
signal(SIGTERM, SIG_IGN)
signal(SIGINT, SIG_IGN)
let term = DispatchSource.makeSignalSource(signal: SIGTERM, queue: .main)
term.setEventHandler { child.terminate() }
term.resume()
let intr = DispatchSource.makeSignalSource(signal: SIGINT, queue: .main)
intr.setEventHandler { child.interrupt() }
intr.resume()
child.terminationHandler = { exit($0.terminationStatus) }
do { try child.run() } catch {
    FileHandle.standardError.write("can't start \(args[0]): \(error)\n".data(using: .utf8)!)
    exit(1)
}
dispatchMain()
'''


def mb_executable() -> Path:
    """The installed `pointman` command (the Python one; `mb` is dropped). Refuses copies inside
    ~/Documents, which launchd jobs can't read."""
    candidates = [Path(sys.executable).with_name("pointman"), Path.home() / ".local" / "bin" / "pointman",
                  Path(sys.argv[0]).resolve()]
    documents = (Path.home() / "Documents").resolve()
    for c in candidates:
        if c.exists() and not c.resolve().is_relative_to(documents):
            return c
    raise SystemExit(
        "launchd can't run mb from inside ~/Documents (macOS privacy rules).\n"
        "Install a copy first, then run this again from it:\n\n"
        "  uv tool install --python 3.12 --with boto3 ~/Documents/message-board\n"
        "  ~/.local/bin/pointman launchd install\n\n"
        "After changing the code: uv tool install --reinstall ~/Documents/message-board")


def build_helper() -> Path:
    """Compile and ad-hoc sign the helper app (skipped if it's already there, so
    macOS keeps recognising it and the permission sticks)."""
    exe = HELPER_APP / "Contents" / "MacOS" / "DailiesAgent"
    if exe.exists():
        return exe
    exe.parent.mkdir(parents=True, exist_ok=True)
    src = HELPER_APP.parent / ".dailies-agent-launcher.swift"
    src.write_text(LAUNCHER_SWIFT, encoding="utf-8")
    try:
        subprocess.run(["swiftc", "-O", "-o", str(exe), str(src)], check=True, capture_output=True, text=True, encoding="utf-8", errors="replace")
    finally:
        src.unlink(missing_ok=True)
    with open(HELPER_APP / "Contents" / "Info.plist", "wb") as f:
        plistlib.dump({
            "CFBundleIdentifier": HELPER_ID, "CFBundleName": "Dailies Agent",
            "CFBundleDisplayName": "Dailies Agent", "CFBundleExecutable": "DailiesAgent",
            "CFBundlePackageType": "APPL", "CFBundleShortVersionString": "1.0", "CFBundleVersion": "1",
            "LSUIElement": True, "LSBackgroundOnly": True,
            "NSDocumentsFolderUsageDescription": "Message Board publishes new work from ~/Documents/youtube for review.",
        }, f)
    subprocess.run(["codesign", "--force", "--sign", "-", "--identifier", HELPER_ID, str(HELPER_APP)],
                   check=True, capture_output=True)
    return exe


def plist(label: str, argv: list[str], log: Path, *, background: bool, env: dict[str, str] | None = None) -> bytes:
    return plistlib.dumps({
        "Label": label,
        "ProgramArguments": argv,
        "RunAtLoad": True,
        "KeepAlive": True,
        "ThrottleInterval": 10,
        "ProcessType": "Background" if background else "Standard",
        "EnvironmentVariables": {"PATH": "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin",
                                 "PYTHONUNBUFFERED": "1", "PYTHONUTF8": "1", "LANG": "en_US.UTF-8",
                                 **(env or {})},
        "StandardOutPath": str(log),
        "StandardErrorPath": str(log),
    })


def install(*, server: bool, agent: bool, port: int, root: Path | None, moved_to: str | None = None) -> None:
    exe = mb_executable()
    LAUNCH_AGENTS.mkdir(parents=True, exist_ok=True)
    LOG_DIR.mkdir(parents=True, exist_ok=True)
    jobs = []
    if server:
        argv = [str(exe), "serve", "--port", str(port)] + (["--moved-to", moved_to] if moved_to else ["--keep-awake"])
        jobs.append(("ai.aurelio.messageboard.server", argv, False, None))
    if agent:
        helper = build_helper()
        env = {"DAILIES_ROOT": str(root)} if root else None
        # at normal priority, not launchd's Background: it answers session lookups and wakes, and in the
        # background tier a busy Mac starved it for minutes (8 Oct: a restart stuck reading its own .pyc files)
        jobs.append(("ai.aurelio.messageboard.agent", [str(helper), str(exe), "node", "run", "--takeover"], False, env))
    for label, argv, background, env in jobs:
        path = LAUNCH_AGENTS / f"{label}.plist"
        _bootout(label)
        path.write_bytes(plist(label, argv, LOG_DIR / f"{label.rsplit('.', 1)[-1]}.log", background=background,
                               env=env))
        for attempt in range(3):
            r = subprocess.run(["launchctl", "bootstrap", f"gui/{os.getuid()}", str(path)], capture_output=True,
                               text=True, encoding="utf-8", errors="replace")
            if r.returncode == 0:
                break
            time.sleep(2)   # "Input/output error" while the old job is still shutting down
        print(f"{label}: {'started' if r.returncode == 0 else 'failed: ' + r.stderr.strip()}")
    print(f"logs: {LOG_DIR}")
    if agent:
        print(f"\nThe agent reads ~/Documents, so macOS may ask whether \"Dailies Agent\" can access it: allow it.\n"
              f"If the agent log shows 'Operation not permitted', add {HELPER_APP} under\n"
              f"System Settings > Privacy & Security > Full Disk Access, then: pointman node service install")


def uninstall(*, server: bool, agent: bool) -> None:
    for label, wanted in (("ai.aurelio.messageboard.server", server), ("ai.aurelio.messageboard.agent", agent)):
        if wanted:
            _bootout(label)
            (LAUNCH_AGENTS / f"{label}.plist").unlink(missing_ok=True)
            print(f"{label}: removed")


def _bootout(label: str) -> None:
    target = f"gui/{os.getuid()}/{label}"
    subprocess.run(["launchctl", "bootout", target], capture_output=True)
    for _ in range(20):   # wait until launchd has really let go of it
        if subprocess.run(["launchctl", "print", target], capture_output=True).returncode != 0:
            return
        time.sleep(0.25)
