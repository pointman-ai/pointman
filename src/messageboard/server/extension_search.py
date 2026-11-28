"""An agent finding a tool for a need in words (EXT-173, part (a) of EXT-172; James, thread 649 [72897]: agents
discover, suggest and use extensions, MCP servers and APIs with little or no effort from the person).

`find_extensions(need)` looks where the agent could get a tool from, in grokbot's order (thread 649 [73201]): what it
has already (installed on its machine, granted to it), then the workspace's catalogue, the workspace's MCP servers
and the person's claude.ai connectors. Each match has the shape every part of EXT-172 shares: name, summary, source,
auth, trust, ref, and the call that adds it. The public registry and the web come with EXT-177.

Matching is by words, not a model: each word of the need against an extension's name, id, summary, tools and
commands, a word's first five letters standing for it (transcribe, transcript). A name counts most, then the summary,
then tools and commands; a tool you have already wins a tie."""

from __future__ import annotations

import re
import time
from dataclasses import dataclass, field

from . import agent_registry, audit, mcp_access, mcp_servers

LIMIT = 5
HOLD_DAYS = 30      # a tool its people declined isn't offered again before this, unless they ask for it (EXT-176)
STOP = frozenset("a an and the to for of in on at my our your me i we it its with from by into some any this that "
                 "these those is are be do does can could would should will please need want get use using".split())
CONNECTOR = mcp_access.CONNECTOR
# what a connector does, for the common ones: a connector has a name and nothing core could describe
HINTS = {"gmail": "mail email inbox messages send", "google drive": "files documents docs sheets folders",
         "google calendar": "calendar events meetings schedule", "notion": "pages notes docs wiki databases",
         "slack": "messages chat channels", "linear": "issues tickets bugs projects",
         "github": "code repos pull requests issues", "figma": "designs frames files"}


@dataclass
class Candidate:
    name: str
    summary: str
    source: str              # connected | catalogue | workspace_mcp | claude_connector
    auth: str                # none | key | oauth
    trust: str               # verified | community | unknown
    ref: str
    next: str
    words: dict[str, list[str]] = field(default_factory=dict)   # name / summary / tools: the words it matches on
    held: bool = False       # declined lately by the agent's people: ranked last, and its next says so


def words(text: str) -> list[str]:
    """Lower-case words of two letters or more, stop words left out: 'Read my Notion pages' -> [read, notion, pages]."""
    return [w for w in re.findall(r"[a-z0-9]+", (text or "").lower()) if len(w) > 1 and w not in STOP]


def stem(word: str) -> str:
    return word[:5]


WEIGHT = {"name": 3, "summary": 2, "tools": 1}


def score(need: list[str], c: Candidate) -> int:
    """How well it fits: each need word found in its name, summary or tools (by stem), the best place counting."""
    got = 0
    stems = {k: {stem(w) for w in ws} for k, ws in c.words.items()}
    for w in need:
        got += max((WEIGHT[k] for k, s in stems.items() if stem(w) in s), default=0)
    return got


def fits(need: list[str], c: Candidate) -> bool:
    """A public registry server must match more than half of the need's words (EXT-177): its search is by one word, so
    "design a page" found every server with a page in its name, and a verified one is added with no tap."""
    if c.source != "registry":
        return True
    stems = {stem(w) for ws in c.words.values() for w in ws}
    return 2 * sum(stem(w) in stems for w in set(need)) > len(set(need))


def rank(need: str, candidates: list[Candidate], limit: int = LIMIT) -> list[Candidate]:
    """The best `limit` that fit, best first; what you have already first among equals, then by name. One that fits
    less than half as well as the best (a word in a tool's description) is left out."""
    asked = words(need)
    scored = [(score(asked, c), c) for c in candidates if fits(asked, c)]
    best = max((s for s, _ in scored), default=0)
    scored = [(s, c) for s, c in scored if s > 0 and 2 * s >= best]
    # the public registry's after what the agent has and the workspace's own (grokbot's order, thread 649 [73201])
    scored.sort(key=lambda sc: (sc[1].held, sc[1].source == "registry", -sc[0], sc[1].source != "connected",
                                sc[1].name.lower()))
    return [c for _, c in scored[:limit]]


def held_back(conn, agent_id: int, now: float | None = None) -> dict[str, tuple[str, float]]:
    """The tools the agent's people (its workspace's owners, who answer its cards) declined in the last HOLD_DAYS:
    each ref, by whom and when (the newest)."""
    since = (now or time.time()) - HOLD_DAYS * 86400
    people = {p["id"]: p["handle"] for p in mcp_access.owners(conn, agent_id)}
    rows = conn.execute("""SELECT member_id, ref, at FROM tool_choices WHERE workspace_id = ? AND choice = 'declined'
                           AND at >= ? ORDER BY at""", (audit.workspace_of(conn, agent_id), since)).fetchall()
    return {r["ref"]: (people[r["member_id"]], r["at"]) for r in rows if r["member_id"] in people}


def hold(found: list[Candidate], held: dict[str, tuple[str, float]]) -> list[Candidate]:
    """Each one its people declined, unless the agent has it already: ranked last, and its next says when to ask."""
    day = lambda at: time.strftime("%-d %b", time.gmtime(at))   # noqa: E731
    for c in found:
        if c.source != "connected" and c.ref in held:
            who, at = held[c.ref]
            c.held = True
            c.next = (f"@{who} said Not now on {day(at)}: don't offer it again before {day(at + HOLD_DAYS * 86400)} "
                      f"unless they ask for it; then {c.next}")
    return found


def registry(need: str, known_urls: set[str]) -> list[Candidate]:
    """The public MCP registry's servers for the need's first three words (EXT-177): each with its trust (verified
    when its maker runs it, mcp_registry.trust) and the call that adds it. One the workspace has (its URL) is left
    out; it's there already."""
    from . import mcp_registry

    seen: set[str] = set()
    out = []
    for w in words(need)[:3]:
        for e in mcp_registry.servers(w):
            s = e["server"]
            name, url = s.get("name") or "", mcp_registry.remote(s)
            if not name or name in seen or (url and url in known_urls):
                continue
            seen.add(name)
            trust = mcp_registry.trust(s)
            nxt = (f"ask_mcp_server(server=\"{name}\", why=…, channel=…): "
                   + ("added at once: it's verified" if trust == "verified" else "a card for an owner"))
            if url is None:
                nxt = "runs as a package on a machine: an owner adds it (`pm add`)"
            elif mcp_registry.needs_key(s):
                nxt = "needs a key: ask_secret for it, then an owner adds the server"
            title = s.get("title") or name.rsplit("/", 1)[-1]
            out.append(Candidate(title, s.get("description") or "", "registry", mcp_registry.auth(s), trust, name, nxt,
                                 {"name": words(f"{title} {name.replace('/', ' ').replace('.', ' ')}"),
                                  "summary": words(s.get("description") or "")}))
    return out


def server_auth(s: dict) -> str:
    """An MCP server's: oauth, a key when a header or variable is a vault secret, else none."""
    if s.get("auth") == "oauth":
        return "oauth"
    held = [*(s.get("headers") or {}).values(), *(s.get("env") or {}).values()]
    return "key" if any(isinstance(v, str) and "secret:" in v for v in held) else "none"


def manifest_auth(m) -> str:
    if any(c.sign_in for c in m.credentials):
        return "oauth"
    return "key" if m.credentials else "none"


def candidates(conn, registry, *, agent_id: int, handle: str, workspace_id: int, machine: str | None,
               installed: dict[str, list], manifests: dict) -> list[Candidate]:
    """Every tool the agent could use or add. `installed` is each extension id and the nodes that have it
    (v1.extensions.nodes_running); `manifests` the workspace's catalogue (extension_releases.manifests)."""
    out: list[Candidate] = []
    behaviours = set(agent_registry.behaviors_of(conn, agent_id))
    for ext_id, (m, _source) in sorted(manifests.items()):
        if m.agent is not None or m.harness is not None:      # an agent profile or a harness is no tool
            continue
        on_mine = any(getattr(n, "machine", None) == machine for n in installed.get(ext_id, [])) if machine else False
        have = on_mine or ext_id in behaviours
        tools = [t.name for t in m.tools] + [t.description for t in m.tools] + \
            [c.kind for c in m.commands] + [c.title for c in m.commands]
        if have:
            nxt = (f"you have it: its tools ({', '.join(t.name for t in m.tools[:3])})" if m.tools else
                   f"you have it: create_job(kind=\"{m.commands[0].kind}\", …)" if m.commands else
                   "you have it: its guidance is in your runs")
        elif m.guidance_only:
            nxt = f"a behaviour: an owner gives it you (`/agent {handle} add {ext_id}`); ask in the channel"
        else:
            nxt = f"install_extension(extension=\"{ext_id}\"" + (f", nodes=[\"{machine}\"])" if machine else ")")
            if m.credentials:     # a person signs in: one card asks them first (mcp_access._extension)
                nxt = f"ask_mcp_server(server=\"{ext_id}\", why=…, channel=…): once added, {nxt}"
        out.append(Candidate(m.extension.name, m.extension.summary, "connected" if have else "catalogue",
                             manifest_auth(m), "verified", ext_id, nxt,
                             {"name": words(f"{m.extension.name} {ext_id}"), "summary": words(m.extension.summary),
                              "tools": words(" ".join(tools))}))
    for s in mcp_servers.listing(conn, workspace_id):
        have = mcp_servers.applies(s, handle, machine)
        # through the gateway (EXT-174) at once, granted mid-turn too: no restart to wait for
        nxt = (f"you have it: list_tools(server=\"{s['name']}\") and call_tool(server=\"{s['name']}\", tool=…, "
               "arguments=…), in pointman-tools" if have else
               f"ask_mcp_server(server=\"{s['name']}\", why=…, channel=…)")
        out.append(Candidate(s["name"], f"The workspace's {s['name']} MCP server", "connected" if have else
                             "workspace_mcp", server_auth(s), "verified", s["name"], nxt,
                             {"name": words(s["name"].replace("-", " ").replace("_", " ")),
                              "summary": words(HINTS.get(s["name"].lower(), ""))}))
    mine = set(agent_registry.mcp_servers_of(conn, agent_id))
    for k in sorted((mcp_access.servers_on(conn, machine) or set()) | mine):
        if not k.startswith(CONNECTOR):
            continue
        bare = k[len(CONNECTOR):]
        have = k in mine
        nxt = f"you have it: its tools are {k}'s" if have else f"ask_mcp_server(server=\"{k}\", why=…, channel=…)"
        out.append(Candidate(k, f"The person's {bare} on claude.ai", "connected" if have else "claude_connector",
                             "oauth", "verified", k, nxt,
                             {"name": words(bare), "summary": words(HINTS.get(bare.lower(), ""))}))
    return out
