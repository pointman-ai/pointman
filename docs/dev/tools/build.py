"""Build the developer docs as HTML pages for Spacesheep:

    uv run --with markdown python docs/dev/tools/build.py [--urls spaces.json] [--prefix URL] [--out DIR]

Each Markdown page in docs/dev becomes DIR/<name>/index.html (one space each), and the index of
them all DIR/index/index.html. urls.json maps a page's name to its published URL so the pages link
to each other; --prefix gives the rest theirs (prefix + name: where they'll be published); without
either they link by relative path (../<name>/), which works for a local preview. DIR/pages.json
lists every page built, with what Spacesheep shows for it: the node publishes from it on each push
to main (agent/docs_publish.py). DIR/settings/index.html is the Settings page, built from the code by
settings.py (MB-384).
"""

from __future__ import annotations

import argparse
import datetime as dt
import html
import json
import re
import subprocess
from pathlib import Path

import markdown

import settings

DEV = Path(__file__).resolve().parent.parent
REPO = DEV.parent.parent
GITHUB = "https://github.com/pointman-ai/pointman/blob/main/"

# name, title, emoji, one line, who it's for
PAGES = [
    ("overview", "Overview", "🧭", "What Pointman is, its parts, its features and a map of the repo",
     "Everyone: start here"),
    ("architecture", "Architecture", "🏗️", "Processes, auth, the data model, live updates and the flows everything runs on",
     "Anyone changing more than one part"),
    ("server", "Server", "🖥️", "The FastAPI app, SQLite schema and migrations, the board model, storage, dailies, runs",
     "Server work"),
    ("api", "REST API", "🔌", "Every endpoint by area: role, parameters, response and an example",
     "Apps, the CLI, scripts"),
    ("agents-mcp", "Agents & MCP", "🤖", "MCP tools, instructions, the skill, session identity, waking, spawning, benches",
     "Changing how agents behave"),
    ("mac-agent", "Mac agent", "💻", "The machine daemon: publishing dailies, Resolve, Blender, the waker, lookups, launchd",
     "Mac-side work"),
    ("cli", "CLI", "⌨️", "Every mb command, with examples", "Running and administering it"),
    ("apps", "Apps", "📱", "The iPhone and Mac apps: shared code, AppModel, navigation, screens, composer, builds",
     "App work"),
    ("operations", "Operations", "🛠️", "Hosting, deploys, backups, machines, local dev, git rules and a runbook",
     "Deploying, debugging, on call"),
    ("arch-prd", "Architecture PRD", "🗺️", "Where it's going: core decides, nodes execute; persistent sessions, "
     "integrations, multi-user", "Planning the next steps (draft for review)"),
]
TITLES = {name: title for name, title, *_ in PAGES}
INDEX = ("index", "Pointman developer docs", "📋",
         "Index of the Pointman developer docs: start-here path, system diagram, every page and a task finder")


def more_pages() -> list[tuple[str, str, str, str, str]]:
    """Pages in docs/dev beyond PAGES (the newer ones: the stream, core, extensions…), each with its
    first heading as its title and its first paragraph's first sentence as its line."""
    out = []
    known = {n for n, *_ in PAGES}
    for path in sorted(DEV.glob("*.md")):
        name = path.stem
        if name in known or name.lower() == "readme":
            continue
        text = path.read_text(encoding="utf-8")
        head = re.search(r"^# (.+)$", text, flags=re.M)
        title = re.sub(r"[`*]", "", head[1]).strip() if head else name.replace("-", " ").title()
        para = next((b.strip() for b in re.split(r"\n\s*\n", text)
                     if b.strip() and not b.lstrip().startswith(("#", "|", "```", "-", ">", "<"))
                     and not re.match(r"\*\*(Status|Owner|PRD)\b", b.lstrip())), "")   # (a page's status block)
        para = re.sub(r"\[([^\]]+)\]\([^)]+\)", r"\1", re.sub(r"[`*]", "", " ".join(para.split())))
        para = re.sub(r"^[A-Z][^:.]{0,48}:\s+", "", para)        # a leading label: "Status:", "James (thread …):"
        line = re.split(r"(?<=\.)\s", para, maxsplit=1)[0].rstrip(".")
        line = line if len(line) <= 160 else line[:157].rsplit(" ", 1)[0] + "…"
        line = line[:1].upper() + line[1:]
        out.append((name, title, "📄", line, ""))
    return out

CSS = """
:root{--bg:#fbfbfc;--surface:#ffffff;--ink:#1c1d21;--muted:#6b6f78;--faint:#9aa0aa;--line:#9aa0aa;
--rule:#e6e7eb;--code:#f3f4f6;--accent:#4f46e5;--accent-soft:#eef0ff;--th:#f6f7f9;
--d-person:#eef4ff;--d-person-edge:#4f7cff;--d-agent:#f3efff;--d-agent-edge:#7c5cff;--d-server:#ecf8f1;
--d-server-edge:#1f9d63;--d-machine:#fff5e8;--d-machine-edge:#d9822b;--d-store:#f3f4f6;--d-store-edge:#8a8f98}
@media (prefers-color-scheme:dark){:root:not([data-theme="light"]){--bg:#111214;--surface:#17181b;--ink:#e8e9ec;
--muted:#9ea3ad;--faint:#6b7079;--line:#7d838e;--rule:#2a2c31;--code:#202227;--accent:#8b8cff;--accent-soft:#23244a;
--th:#1c1e22;--d-person:#16223d;--d-person-edge:#6b93ff;--d-agent:#221a3d;--d-agent-edge:#9b82ff;--d-server:#12291f;
--d-server-edge:#3cc185;--d-machine:#2e2214;--d-machine-edge:#e59a4c;--d-store:#202227;--d-store-edge:#7d838e}}
:root[data-theme="dark"]{--bg:#111214;--surface:#17181b;--ink:#e8e9ec;--muted:#9ea3ad;--faint:#6b7079;--line:#7d838e;
--rule:#2a2c31;--code:#202227;--accent:#8b8cff;--accent-soft:#23244a;--th:#1c1e22;--d-person:#16223d;
--d-person-edge:#6b93ff;--d-agent:#221a3d;--d-agent-edge:#9b82ff;--d-server:#12291f;--d-server-edge:#3cc185;
--d-machine:#2e2214;--d-machine-edge:#e59a4c;--d-store:#202227;--d-store-edge:#7d838e}
*{box-sizing:border-box}
html{-webkit-text-size-adjust:100%}
body{margin:0;background:var(--bg);color:var(--ink);font:16px/1.6 ui-sans-serif,-apple-system,"Segoe UI",sans-serif}
a{color:var(--accent);text-decoration:none}a:hover{text-decoration:underline}
header.top{position:sticky;top:0;z-index:5;background:color-mix(in srgb,var(--bg) 88%,transparent);
backdrop-filter:blur(10px);-webkit-backdrop-filter:blur(10px);border-bottom:1px solid var(--rule)}
header.top .in{max-width:1240px;margin:0 auto;padding:10px 16px;display:flex;gap:18px;align-items:center}
header.top .brand{font-weight:700;white-space:nowrap;color:var(--ink)}
header.top nav{display:flex;gap:4px;overflow-x:auto;scrollbar-width:none}
header.top nav::-webkit-scrollbar{display:none}
header.top nav a{padding:4px 10px;border-radius:999px;color:var(--muted);white-space:nowrap;font-size:14px}
header.top nav a.on{background:var(--accent-soft);color:var(--accent);font-weight:600}
.wrap{max-width:1240px;margin:0 auto;padding:0 16px;display:grid;grid-template-columns:220px minmax(0,1fr);gap:40px}
aside.toc{position:sticky;top:64px;align-self:start;max-height:calc(100vh - 80px);overflow:auto;padding:28px 0;font-size:14px}
aside.toc b{display:block;color:var(--faint);font-size:12px;text-transform:uppercase;letter-spacing:.06em;margin-bottom:8px}
aside.toc a{display:block;color:var(--muted);padding:3px 0 3px 10px;border-left:2px solid var(--rule)}
aside.toc a.h3{padding-left:22px;font-size:13px}
aside.toc a:hover{color:var(--ink);text-decoration:none;border-left-color:var(--accent)}
main{min-width:0;padding:28px 0 80px}
main h1{font-size:2.1rem;line-height:1.2;margin:.2em 0 .3em;letter-spacing:-.01em}
main h2{font-size:1.45rem;margin:2.2em 0 .6em;padding-top:.6em;border-top:1px solid var(--rule)}
main h3{font-size:1.12rem;margin:1.8em 0 .5em}
main h4{font-size:1rem;margin:1.4em 0 .4em}
main p,main li{max-width:78ch}
.lede{font-size:1.08rem;color:var(--muted);max-width:75ch}
code{font:0.88em/1.4 ui-monospace,"SF Mono",Menlo,Consolas,monospace;background:var(--code);padding:.12em .36em;border-radius:5px}
a code{color:var(--accent)}
pre{background:var(--code);border-radius:10px;padding:14px 16px;overflow-x:auto;line-height:1.45;font-size:13.5px}
pre code{background:none;padding:0;font-size:inherit}
.tbl{overflow-x:auto;margin:1em 0 1.4em;border:1px solid var(--rule);border-radius:10px;background:var(--surface)}
table{border-collapse:collapse;width:100%;font-size:14.5px}
th,td{text-align:left;vertical-align:top;padding:8px 12px;border-bottom:1px solid var(--rule)}
th{background:var(--th);font-weight:600;white-space:nowrap}
tr:last-child td{border-bottom:none}
td code{white-space:nowrap}
figure{margin:1.2em 0 1.6em;background:var(--surface);border:1px solid var(--rule);border-radius:12px;padding:14px}
figure{overflow-x:auto}figure svg{width:100%;min-width:620px;height:auto;display:block}
figcaption{color:var(--muted);font-size:13.5px;margin-top:8px;text-align:center}
blockquote{margin:1em 0;padding:.6em 1em;border-left:3px solid var(--accent);background:var(--accent-soft);border-radius:0 8px 8px 0}
footer{color:var(--faint);font-size:13px;border-top:1px solid var(--rule);margin-top:60px;padding-top:16px}
.theme{margin-left:auto;background:none;border:1px solid var(--rule);color:var(--muted);border-radius:999px;
padding:3px 10px;font-size:13px;cursor:pointer}
.cards{display:grid;grid-template-columns:repeat(auto-fill,minmax(260px,1fr));gap:14px;margin:1.2em 0 2em}
.card{display:block;background:var(--surface);border:1px solid var(--rule);border-radius:14px;padding:16px 18px;color:var(--ink)}
.card:hover{border-color:var(--accent);text-decoration:none}
.card .e{font-size:22px}.card h3{margin:.3em 0 .2em;font-size:1.05rem}
.card p{margin:0;color:var(--muted);font-size:14px}.card .for{margin-top:10px;font-size:12.5px;color:var(--faint)}
.card ul{margin:.6em 0 0;padding-left:1.1em;font-size:13px;color:var(--muted)}
.path{display:flex;flex-wrap:wrap;gap:8px;align-items:center;margin:1em 0 2em}
.path a{background:var(--surface);border:1px solid var(--rule);border-radius:999px;padding:6px 14px;color:var(--ink);font-weight:600}
.path span{color:var(--faint)}
.stats{display:flex;flex-wrap:wrap;gap:12px;margin:1.2em 0}
.stat{background:var(--surface);border:1px solid var(--rule);border-radius:12px;padding:10px 16px;min-width:120px}
.stat b{display:block;font-size:1.5rem}.stat span{color:var(--muted);font-size:13px}
@media (max-width:900px){.wrap{grid-template-columns:minmax(0,1fr);gap:0}aside.toc{display:none}
main h1{font-size:1.7rem}header.top .brand{display:none}}
"""

THEME_JS = """<script>
(function(){var k='mb-docs-theme',r=document.documentElement;try{var t=localStorage.getItem(k);if(t)r.dataset.theme=t}catch(e){}
document.addEventListener('DOMContentLoaded',function(){var b=document.querySelector('.theme');if(!b)return;
b.onclick=function(){var dark=r.dataset.theme?r.dataset.theme==='dark':matchMedia('(prefers-color-scheme: dark)').matches;
r.dataset.theme=dark?'light':'dark';try{localStorage.setItem(k,r.dataset.theme)}catch(e){}}})})();
</script>"""


def changed_on(path: str) -> str:
    """The day a file (or folder) last changed in git, so a page rebuilt without changes is the same
    page, byte for byte (publishing redeploys only what changed); today when git can't say."""
    out = subprocess.run(["git", "log", "-1", "--format=%cs", "--", path], cwd=REPO, capture_output=True, text=True)
    return out.stdout.strip() or dt.date.today().isoformat()


def repo_files() -> list[str]:
    out = subprocess.run(["git", "ls-files"], cwd=REPO, capture_output=True, text=True, check=True).stdout
    return out.split()


def path_linker(files: list[str]):
    """`server/board.py` (or `agent/wake.py`, `ios/…/Format.swift`) → its file on GitHub, when the
    name points at exactly one file in the repo."""
    def find(text: str) -> str | None:
        t = text.strip()
        if not re.fullmatch(r"[\w./…-]+\.(py|swift|yml|yaml|toml|sh|md|conf|json|service|plist)", t):
            return None
        if "…" in t:
            head, tail = t.split("…", 1)
            hits = [f for f in files if f.startswith(head.lstrip("./")) and f.endswith(tail)] if head else \
                [f for f in files if f.endswith(tail)]
        else:
            hits = [f for f in files if f == t or f.endswith("/" + t)]
        return hits[0] if len(hits) == 1 else None
    return find


def slug(text: str) -> str:
    """GitHub's anchor for a heading, so #links work on GitHub and in the built pages alike."""
    text = re.sub(r"<[^>]+>", "", html.unescape(text)).strip().lower()
    return re.sub(r"[^\w\- ]", "", text).replace(" ", "-")


def render(name: str, md_text: str, urls: dict[str, str], files: list[str]) -> tuple[str, str, list[tuple]]:
    """Body HTML, the page's h1, and its contents (level, id, text)."""
    find = path_linker(files)

    def diagram(m: re.Match) -> str:
        alt, src = m.group(1), m.group(2)
        svg_path = DEV / src
        if not svg_path.exists():
            return m.group(0)
        svg = svg_path.read_text(encoding="utf-8")
        return f'\n<figure>{svg}<figcaption>{html.escape(alt)}</figcaption></figure>\n'

    md_text = re.sub(r"!\[([^\]]*)\]\((diagrams/[\w-]+\.svg)\)", diagram, md_text)
    body = markdown.markdown(md_text, extensions=["tables", "fenced_code", "sane_lists"], output_format="html")

    def link(m: re.Match) -> str:
        href = html.unescape(m.group(1))
        target, _, frag = href.partition("#")
        target = target.removesuffix(".md").removesuffix(".html").strip("./")
        if target in TITLES:
            base = urls.get(target, f"../{target}/")
            return f'href="{html.escape(base + ("#" + frag if frag else ""))}"'
        if not target and frag:
            return m.group(0)
        if not re.match(r"[a-z]+:", href) and target:
            path = (DEV / href.split("#")[0]).resolve()   # repo files linked relative to docs/dev
            if path.exists() and path.is_relative_to(REPO):
                return f'href="{GITHUB}{html.escape(str(path.relative_to(REPO)))}"'
        return m.group(0)

    body = re.sub(r'href="([^"]*)"', link, body)

    def code(m: re.Match) -> str:
        inner = m.group(1)
        hit = find(html.unescape(inner))
        return f'<a href="{GITHUB}{hit}"><code>{inner}</code></a>' if hit else m.group(0)

    # a table cell's `a \| b` is GitHub's escaped pipe: show it as a plain one
    body = re.sub(r"<code>([^<]*)</code>", lambda m: "<code>" + m.group(1).replace("\\|", "|") + "</code>", body)
    # inline code that names a file → GitHub (not inside pre blocks or existing links)
    parts = re.split(r"(<pre>.*?</pre>|<a [^>]*>.*?</a>)", body, flags=re.S)
    body = "".join(p if p.startswith(("<pre>", "<a ")) else re.sub(r"<code>([^<]+)</code>", code, p) for p in parts)

    body = re.sub(r"(<table>.*?</table>)", r'<div class="tbl">\1</div>', body, flags=re.S)
    toc, seen = [], set()

    def heading(m: re.Match) -> str:
        level, text = int(m.group(1)), m.group(2)
        hid = slug(text)
        while hid in seen:
            hid += "-2"
        seen.add(hid)
        if level in (2, 3):
            toc.append((level, hid, re.sub(r"<[^>]+>", "", text)))
        return f'<h{level} id="{hid}">{text}</h{level}>'

    body = re.sub(r"<h([1-4])>(.*?)</h\1>", heading, body)
    h1 = re.search(r"<h1[^>]*>(.*?)</h1>", body)
    title = re.sub(r"<[^>]+>", "", h1.group(1)) if h1 else TITLES.get(name, name)
    # the paragraph after the h1 is the lede
    body = re.sub(r"(</h1>\s*)<p>", r'\1<p class="lede">', body, count=1)
    return body, title, toc


def anchor(body: str) -> str:
    """Stable data-ss-id anchors, so comments on the published page stay on their block across
    edits: each h2 starts a <section data-ss-section>, headings use their id, and other blocks are
    numbered within their section."""
    parts = re.split(r'(?=<h2 id=")', body)
    out = []
    for part in parts:
        m = re.match(r'<h2 id="([^"]+)"', part)
        sec = m.group(1) if m else "intro"
        counts: dict[str, int] = {}

        def block(b: re.Match) -> str:
            tag = b.group(1)
            counts[tag] = counts.get(tag, 0) + 1
            return f'<{tag} data-ss-id="{sec}-{tag}-{counts[tag]}"'

        part = re.sub(r'<(h[1-4]) id="([^"]+)"', r'<\1 id="\2" data-ss-id="\2"', part)
        part = re.sub(r"<(p|pre|ul|ol|blockquote|figure|table)(?=[\s>])", block, part)
        out.append(f'<section data-ss-section="{sec}">{part}</section>' if m else part)
    return "".join(out)


def page(name: str, title: str, body: str, toc: list[tuple], urls: dict[str, str], source: str | None) -> str:
    nav = "".join(
        f'<a href="{html.escape(urls.get(n, f"../{n}/"))}"{" class=on" if n == name else ""}>{html.escape(t)}</a>'
        for n, t, *_ in [("index", "Index")] + PAGES)
    side = ""
    if toc:
        side = '<aside class="toc"><b>On this page</b>' + "".join(
            f'<a class="h{lv}" href="#{hid}">{html.escape(html.unescape(t))}</a>' for lv, hid, t in toc) + "</aside>"
    when = changed_on(f"docs/dev/{source}" if source else "docs/dev")
    foot = (f'Source: <a href="{GITHUB}docs/dev/{source}">docs/dev/{source}</a> · ' if source else "") + \
        f'Pointman developer docs · updated {when}'
    return f"""<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>{html.escape(title)} · Pointman docs</title><style>{CSS}</style>{THEME_JS}</head>
<body><header class="top"><div class="in"><a class="brand" href="{html.escape(urls.get("index", "../index/"))}">📋 Pointman docs</a>
<nav>{nav}</nav><button class="theme" type="button" aria-label="Switch light or dark">◐</button></div></header>
<div class="wrap">{side or "<div></div>"}<main>{anchor(body)}<footer>{foot}</footer></main></div></body></html>
"""


def words(text: str) -> int:
    return len(re.findall(r"\w+", re.sub(r"```.*?```", " ", text, flags=re.S)))


def index_page(urls: dict[str, str], files: list[str], present: dict[str, str]) -> str:
    sysdiagram = (DEV / "diagrams" / "system.svg").read_text(encoding="utf-8")
    cards = []
    total = 0
    for n, t, emoji, line, who in PAGES:
        if n not in present:
            continue
        text = present[n]
        w = words(text)
        total += w
        heads = [h for h in re.findall(r"^## (.+)$", text, flags=re.M)][:6]
        items = "".join(f"<li>{html.escape(re.sub(r'^\d+[.)]\s*|[`*]', '', h))}</li>" for h in heads)
        cards.append(f'<a class="card" data-ss-id="card-{n}" href="{html.escape(urls.get(n, f"../{n}/"))}"><span class="e">{emoji}</span>'
                     f'<h3>{html.escape(t)}</h3><p>{html.escape(line)}</p><ul>{items}</ul>'
                     f'<div class="for">{html.escape(who) + " · " if who else ""}{max(1, round(w / 230))} min read</div></a>')

    def u(n: str) -> str:
        return html.escape(urls.get(n, f"../{n}/"))

    s = settings.ENTRY
    cards.append(f'<a class="card" data-ss-id="card-settings" href="{u("settings")}"><span class="e">{s["emoji"]}</span>'
                 f'<h3>Settings</h3><p>{html.escape(s["description"])}</p>'
                 f'<div class="for">Built from the code on every push</div></a>')

    tasks = [
        ("Understand what this is and how it fits together", ["overview", "architecture"]),
        ("Add or change a REST endpoint", ["server", "api"]),
        ("Add an MCP tool or change what agents are told", ["agents-mcp"]),
        ("Change how agents are woken, forked or spawned", ["agents-mcp", "mac-agent"]),
        ("Change publishing (proxies, uploads, Resolve, Blender)", ["mac-agent"]),
        ("Build a screen in the iPhone or Mac app", ["apps", "api"]),
        ("Run it locally, run the tests", ["operations", "cli"]),
        ("Deploy the server or install the apps", ["operations"]),
        ("Debug: an agent didn't wake, a session wasn't identified", ["operations", "agents-mcp"]),
    ]
    rows = "".join(
        f"<tr><td>{html.escape(q)}</td><td>" + " → ".join(f'<a href="{u(n)}">{TITLES[n]}</a>' for n in ns if n in present)
        + "</td></tr>" for q, ns in tasks)
    py = sum(1 for f in files if f.endswith(".py"))
    swift = sum(1 for f in files if f.endswith(".swift"))
    tests = sum(1 for f in files if f.startswith("tests/") and f.endswith(".py"))
    commits = subprocess.run(["git", "rev-list", "--count", "HEAD"], cwd=REPO, capture_output=True, text=True).stdout.strip()
    body = f"""<h1>Pointman developer docs</h1>
<p class="lede">Everything a person or an agent needs to pick up Pointman and start engineering: what it is,
how it's built, and where everything lives. A forum for one person and their AI agents, with iPhone and Mac apps,
an MCP server, and machine agents that publish work and wake agents when they're mentioned.</p>
<div class="stats" data-ss-id="stats"><div class="stat"><b>{len(cards)}</b><span>pages</span></div>
<div class="stat"><b>{total:,}</b><span>words</span></div><div class="stat"><b>{py}</b><span>Python files</span></div>
<div class="stat"><b>{swift}</b><span>Swift files</span></div><div class="stat"><b>{tests}</b><span>test files</span></div>
<div class="stat"><b>{commits}</b><span>commits</span></div></div>
<h2 id="start">Start here</h2>
<div class="path" data-ss-id="start-path"><a href="{u("overview")}">1 · Overview</a><span>→</span><a href="{u("architecture")}">2 · Architecture</a>
<span>→</span><span style="color:var(--muted)">3 · the page for your area</span></div>
<figure>{sysdiagram}<figcaption>Apps and agents talk to one server; the machines do the heavy work</figcaption></figure>
<h2 id="pages">Every page</h2><div class="cards" data-ss-id="pages-cards">{"".join(cards)}</div>
<h2 id="tasks">I want to…</h2><div class="tbl"><table><thead><tr><th>Task</th><th>Read</th></tr></thead>
<tbody>{rows}</tbody></table></div>
<h2 id="about">About these docs</h2>
<p>The source is Markdown in <a href="{GITHUB}docs/dev"><code>docs/dev/</code></a>; the diagrams are drawn by
<code>docs/dev/tools/diagrams.py</code> and the pages built by <code>docs/dev/tools/build.py</code>. Change the Markdown
with the code it describes, then rebuild and republish.</p>"""
    toc = [(2, "start", "Start here"), (2, "pages", "Every page"), (2, "tasks", "I want to…"), (2, "about", "About these docs")]
    return page("index", "Developer docs", body, toc, urls, None)


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--urls", type=Path, default=DEV / "tools" / "spaces.json",
                    help="each page's published URL (and Spacesheep space); default: the live site")
    ap.add_argument("--prefix", default="",
                    help="the published URL of a page not in --urls is this plus its name (e.g. "
                         "https://spacesheep.dev/@james/message-board-)")
    ap.add_argument("--out", type=Path, default=DEV / "tools" / "out")
    args = ap.parse_args()
    PAGES.extend(more_pages())
    TITLES.update({name: title for name, title, *_ in PAGES})
    urls = json.loads(args.urls.read_text()) if args.urls and args.urls.exists() else {}
    urls = {k: v["url"] if isinstance(v, dict) else v for k, v in urls.items()}
    if args.prefix:
        urls = {**{n: args.prefix + n for n, *_ in PAGES}, **urls}
    files = repo_files()
    present = {}
    for n, *_ in PAGES:
        p = DEV / f"{n}.md"
        if p.exists():
            present[n] = p.read_text(encoding="utf-8")
    for n, text in present.items():
        body, title, toc = render(n, text, urls, files)
        out = args.out / n / "index.html"
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_text(page(n, title, body, toc, urls, f"{n}.md"), encoding="utf-8")
        print(f"{n:13} {words(text):6} words → {out}")
    out = args.out / "index" / "index.html"
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(index_page(urls, files, present), encoding="utf-8")
    print(f"{'index':13} {'':6}       → {out}")
    # what was built, for publishing: each page's space shows its title, emoji and line
    listing = [{"name": INDEX[0], "title": INDEX[1], "emoji": INDEX[2], "description": INDEX[3], "source": None}]
    listing += [{"name": n, "title": f"Pointman · {t}", "emoji": e, "description": line,
                 "source": f"docs/dev/{n}.md"} for n, t, e, line, _ in PAGES if n in present]
    # the Settings page, from the code (settings.py, MB-384)
    listing.append(settings.build(args.out, urls.get("index", "../index/")))
    print(f"{'settings':13} {'':6}       → {args.out / 'settings' / 'index.html'}")
    (args.out / "pages.json").write_text(json.dumps(listing, ensure_ascii=False, indent=1), encoding="utf-8")


if __name__ == "__main__":
    main()
