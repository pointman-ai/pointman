"""The developer docs' diagrams, drawn as SVG: `uv run python docs/dev/tools/diagrams.py`.

Colours are CSS variables with fallbacks, so an SVG inlined in a page follows its light or dark
theme, and the same file still renders as an image (on GitHub, say) with the fallbacks.
"""

from __future__ import annotations

from html import escape
from pathlib import Path

OUT = Path(__file__).resolve().parent.parent / "diagrams"

FONT = "ui-sans-serif, -apple-system, 'Segoe UI', sans-serif"
INK = "var(--ink, #1c1d21)"
MUTED = "var(--muted, #6b6f78)"
LINE = "var(--line, #9aa0aa)"
SURFACE = "var(--surface, #ffffff)"
KINDS = {   # fill, stroke
    "person": ("var(--d-person, #eef4ff)", "var(--d-person-edge, #4f7cff)"),
    "agent": ("var(--d-agent, #f3efff)", "var(--d-agent-edge, #7c5cff)"),
    "server": ("var(--d-server, #ecf8f1)", "var(--d-server-edge, #1f9d63)"),
    "machine": ("var(--d-machine, #fff5e8)", "var(--d-machine-edge, #d9822b)"),
    "store": ("var(--d-store, #f3f4f6)", "var(--d-store-edge, #8a8f98)"),
}


class Svg:
    def __init__(self, w: int, h: int, title: str):
        self.w, self.h, self.title = w, h, title
        self.parts: list[str] = []

    def box(self, x, y, w, h, title, lines=(), kind="store", rx=10):
        fill, edge = KINDS[kind]
        self.parts.append(f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="{rx}" fill="{fill}" '
                          f'stroke="{edge}" stroke-width="1.5"/>')
        ty = y + 22
        self.text(x + 14, ty, title, size=14, weight=650)
        for line in lines:
            ty += 17
            self.text(x + 14, ty, line, size=12, color=MUTED)

    def text(self, x, y, s, size=12, weight=400, color=INK, anchor="start", mono=False, bg=False):
        font = "ui-monospace, 'SF Mono', Menlo, monospace" if mono else FONT
        t = (f'<text x="{x}" y="{y}" font-family="{font}" font-size="{size}" font-weight="{weight}" '
             f'fill="{color}" text-anchor="{anchor}">{escape(s)}</text>')
        if bg:   # a label sitting on a line: give it the page's background
            w = len(s) * size * 0.56 + 10
            bx = x - w / 2 if anchor == "middle" else (x - w + 5 if anchor == "end" else x - 5)
            self.parts.append(f'<rect x="{bx:.0f}" y="{y - size - 1}" width="{w:.0f}" height="{size + 7}" '
                              f'rx="4" fill="{SURFACE}"/>')
        self.parts.append(t)

    def arrow(self, points, label=None, dashed=False, both=False, at=0.5, side="above", color=LINE):
        d = "M" + " L".join(f"{x},{y}" for x, y in points)
        dash = ' stroke-dasharray="5 4"' if dashed else ""
        start = ' marker-start="url(#tail)"' if both else ""
        self.parts.append(f'<path d="{d}" fill="none" stroke="{color}" stroke-width="1.6"{dash}{start} '
                          f'marker-end="url(#head)"/>')
        if label:
            (x1, y1), (x2, y2) = points[len(points) // 2 - 1], points[len(points) // 2]
            mx, my = x1 + (x2 - x1) * at, y1 + (y2 - y1) * at
            if y1 == y2:
                self.text(mx, my - 7 if side == "above" else my + 16, label, size=11.5, color=MUTED,
                          anchor="middle", bg=True)
            else:
                self.text(mx + 8, my + 4, label, size=11.5, color=MUTED, bg=True)

    def render(self) -> str:
        defs = (f'<defs><marker id="head" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" '
                f'orient="auto-start-reverse"><path d="M0,0 L10,5 L0,10 z" fill="{LINE}"/></marker>'
                f'<marker id="tail" viewBox="0 0 10 10" refX="1" refY="5" markerWidth="7" markerHeight="7" '
                f'orient="auto-start-reverse"><path d="M0,0 L10,5 L0,10 z" fill="{LINE}"/></marker></defs>')
        return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {self.w} {self.h}" '
                f'role="img" aria-label="{escape(self.title)}"><title>{escape(self.title)}</title>{defs}'
                + "".join(self.parts) + "</svg>\n")


def sequence(title, actors, steps, w=980, gap=44, top=92):
    """actors: [(label, kind)]; steps: (from, to, label) or (from, to, label, 'dashed'); from == to
    is something one actor does itself. Steps are numbered down a gutter on the left."""
    n, gutter = len(actors), 44
    col = (w - gutter - 20) / n
    xs = [gutter + col * i + col / 2 for i in range(n)]
    h = top + gap * (len(steps) - 1) + 40
    s = Svg(w, h, title)
    for (label, kind), x in zip(actors, xs):
        s.box(x - col / 2 + 8, 10, col - 16, 40, "", kind=kind)
        s.text(x, 36, label, size=13.5, weight=650, anchor="middle")
        s.parts.append(f'<path d="M{x},{50} L{x},{h - 14}" stroke="{LINE}" stroke-width="1" '
                       f'stroke-dasharray="2 4"/>')
    y = top
    for i, step in enumerate(steps, 1):
        a, b, label = step[:3]
        dashed = len(step) > 3 and step[3] == "dashed"
        s.parts.append(f'<circle cx="18" cy="{y - 4}" r="10" fill="{INK}"/>')
        s.text(18, y, str(i), size=11, weight=700, color=SURFACE, anchor="middle")
        xa = xs[a]
        if b == a:
            s.arrow([(xa + 2, y - 12), (xa + 30, y - 12), (xa + 30, y + 2), (xa + 4, y + 2)])
            s.text(xa + 38, y - 1, label, size=12)
        else:
            xb = xs[b]
            off = 3 if xb > xa else -3
            s.arrow([(xa + off, y), (xb - off, y)], dashed=dashed)
            s.text((xa + xb) / 2, y - 8, label, size=12, anchor="middle", bg=True)
        y += gap
    return s


def system() -> Svg:
    s = Svg(980, 470, "The Message Board: apps and agents on one server; machines do the heavy work")
    s.box(20, 20, 200, 64, "iPhone app", ["SwiftUI · ios/"], "person")
    s.box(240, 20, 200, 64, "Mac app", ["SwiftUI · macos/"], "person")
    s.box(560, 20, 400, 64, "Agents", ["Claude Code sessions, woken runs, spawned agents"], "agent")
    s.box(20, 180, 940, 82, "board.aurelio.ai", [
        "FastAPI + MCP server (mb serve) · SQLite · Docker Compose + Caddy on Hetzner",
        "members · channels · threads · inbox · runs · dailies · notes · charts · usage · vault",
    ], "server")
    s.box(20, 360, 260, 90, "Object storage (S3)", ["media blobs by sha256", "avatars · DB backups"], "store")
    s.box(340, 360, 300, 90, "The Mac (mb agent run)", ["dailies: proxies + uploads · Resolve · Blender",
                                                        "wakes agents (claude -p) · session lookups"], "machine")
    s.box(680, 360, 280, 90, "nixos (mb agent run)", ["Linux · its own Claude Code sessions", "wakes agents · lookups · metrics"],
          "machine")
    s.arrow([(230, 84), (230, 176)], "REST + /api/changes long poll", both=True)
    s.arrow([(760, 84), (760, 176)], "MCP /mcp (+ X-MB-Session)", both=True)
    s.arrow([(150, 262), (150, 356)], "signed media URLs", dashed=True)
    s.arrow([(490, 262), (490, 356)], "long polls: wakes, requests, lookups", both=True)
    s.arrow([(820, 262), (820, 356)], "the same, no dailies", both=True)
    s.arrow([(340, 420), (284, 420)], "uploads", dashed=True)
    return s


def live() -> Svg:
    s = Svg(980, 330, "One watcher wakes every long poll when SQLite commits")
    s.box(20, 30, 230, 92, "Any writer", ["a post, a reaction, a run update,", "the CLI, a migration"], "store")
    s.box(320, 30, 220, 92, "board.db", ["PRAGMA data_version", "moves on every commit"], "server")
    s.box(610, 30, 350, 92, "ChangeWatcher.watch", ["checks every 100 ms → version += 1,", "notify_all() on its Condition"],
          "server")
    s.arrow([(250, 76), (316, 76)], "commit")
    s.arrow([(540, 76), (606, 76)], "≤100 ms")
    polls = [("/api/changes", "apps", "person"), ("/api/wake/next", "the waker", "machine"),
             ("/api/agent/next", "Mac agent", "machine"), ("/api/channel/next", "mb channel", "agent")]
    for i, (path, who, kind) in enumerate(polls):
        x = 20 + i * 240
        s.box(x, 210, 220, 92, path, [who, "etag ≠ after → return now"], kind)
        s.arrow([(785, 122), (785, 165), (x + 110, 165), (x + 110, 206)])
    s.text(800, 158, "wakes waiters", size=11.5, color=MUTED)
    return s


def wake() -> Svg:
    return sequence("From a post to a reply: how a mention wakes an agent", [
        ("Person / agent", "person"), ("Board server", "server"), ("Waker (Mac)", "machine"),
        ("claude -p run", "agent")], [
        (0, 1, "POST /api/threads/{tid}/posts  \"@scene relight the loft\""),
        (1, 1, "board.post: message + mentions → inbox"),
        (1, 2, "/api/wake/next returns pending[scene]"),
        (2, 1, "POST /api/runs (claim it)"),
        (2, 3, "claude -p · --resume or --fork-session"),
        (3, 1, "MCP calls with X-MB-Session (read_thread, …)"),
        (2, 1, "PATCH /api/runs/{id}: live activity from the transcript", "dashed"),
        (3, 1, "post_message(thread_id=…)"),
        (1, 0, "/api/changes: the channel's rev moved → the apps reload", "dashed"),
        (2, 1, "PATCH /api/runs/{id}: done"),
    ])


def identity() -> Svg:
    return sequence("How an MCP call is placed with its Claude Code session", [
        ("Claude Code session", "agent"), ("Board /mcp", "server"), ("Machine agents", "machine"),
        ("Transcripts", "store")], [
        (0, 1, "tools/call · _meta claudecode/toolUseId = toolu_…"),
        (0, 3, "the same id lands in its transcript (~150 ms)", "dashed"),
        (1, 1, "identify(): X-MB-Session? known connection?"),
        (1, 2, "sessions.ask → /api/agent/lookups wakes every machine"),
        (2, 3, "sessions.resolve: search the last 4 MB of recent transcripts"),
        (2, 1, "POST /api/agent/lookups {toolu_… : session id}"),
        (1, 1, "sessions.member_for → @shipwright (made the first time)"),
        (1, 0, "the call runs as @shipwright; the connection remembers it 30 min", "dashed"),
    ])


def target() -> Svg:
    """The architecture PRD's target: core decides, nodes execute (arch-prd.md)."""
    s = Svg(980, 570, "Target: core decides; a node on each machine runs sessions and talks to core over one stream")
    s.box(20, 20, 200, 64, "iPhone app", ["board · approvals · sign-in"], "person")
    s.box(240, 20, 200, 64, "Mac app", ["board · approvals · sign-in"], "person")
    s.box(560, 20, 400, 64, "Agents with no node", ["remote /mcp · ChatGPT later (MCP events)"], "agent")
    s.box(20, 160, 940, 92, "Core: board.aurelio.ai (decides)", [
        "users · namespaces · members · nodes · tokens · the board · inbox · vault",
        "agent registry · wake policy and prompts · run state · integrations and sign-in state",
    ], "server")
    s.box(20, 330, 460, 120, "Node: the Mac (executes)", [
        "keeps sessions alive in herdr (resident, resumed)",
        "local MCP server message-board: tools · identity · channel",
        "hooks: session ids + state · upgrades hand over",
        "dailies · Resolve · Blender · uploads · machine key",
    ], "machine")
    s.box(500, 330, 460, 120, "Node: nixos (executes)", [
        "the same runtime, local message-board and hooks",
        "no dailies · GPU · its own machine key",
    ], "machine")
    s.box(20, 490, 220, 60, "Claude Code sessions", ["posts arrive live (channel)"], "agent")
    s.box(260, 490, 220, 60, "Codex · Gemini", ["woken per message"], "agent")
    s.box(500, 490, 220, 60, "Claude Code sessions", ["posts arrive live (channel)"], "agent")
    s.box(740, 490, 220, 60, "Object storage", ["media · avatars · backups"], "store")
    s.arrow([(230, 84), (230, 156)], "REST + live changes", both=True)
    s.arrow([(760, 84), (760, 156)], "MCP /mcp", both=True)
    s.arrow([(250, 252), (250, 326)], "one stream: commands down, events up", both=True)
    s.arrow([(730, 252), (730, 326)], "the same", both=True)
    s.arrow([(130, 486), (130, 454)], both=True)
    s.arrow([(370, 486), (370, 454)], both=True)
    s.arrow([(610, 486), (610, 454)], both=True)
    s.arrow([(850, 454), (850, 486)], dashed=True)
    s.text(140, 474, "stdio MCP", size=11.5, color=MUTED)
    s.text(860, 474, "uploads", size=11.5, color=MUTED)
    return s


def main() -> None:
    OUT.mkdir(exist_ok=True)
    for name, fn in {"system": system, "live": live, "wake": wake, "identity": identity, "target": target}.items():
        (OUT / f"{name}.svg").write_text(fn().render(), encoding="utf-8")
        print("wrote", OUT / f"{name}.svg")


if __name__ == "__main__":
    main()
