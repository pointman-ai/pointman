"""Builds the page from surfaces.json (proto/tools/surfaces.py's output). Every route, tool and command on it comes
from the .proto drafts; this only lays them out."""
import html, json, sys

d = json.load(open(sys.argv[1]))
out = sys.argv[2]
E = html.escape
calls = [m for s in d["services"] for m in s["methods"]]
tools = [m for m in calls if m["mcp"]]

def short(doc):
    """A call's description for a table cell: up to its first pause, at most 10 words."""
    import re
    first = re.split(r"[:.,]", doc, maxsplit=1)[0].strip()
    words = first.split()
    return " ".join(words[:10])

def inputs_cell(m):
    """Its inputs for a table cell: required ones first, at most six, then how many more."""
    names = [f["name"] + "*" for f in m["fields"] if f["required"]] + [f["name"] for f in m["fields"] if not f["required"]]
    return ", ".join(names[:6]) + (f", +{len(names) - 6} more" if len(names) > 6 else "")

def id_hint(t):
    return t.endswith(" id") or t.startswith("list of ") and t.endswith(" id")

def mcp_schema(m):
    props, req = {}, []
    for f in m["fields"]:
        t = f["type"]
        if t.endswith(" id"):
            p = {"type": "string", "description": (f["doc"] + f" A {t}.").strip()}
        elif t.startswith("list of"):
            inner = t[8:]
            p = {"type": "array", "items": {"type": "string"} if inner.endswith(" id") else {"$ref": f"#/$defs/{inner}"}}
            if f.get("words"):   # plain words where a block goes are a text block
                p["items"] = {"anyOf": [{"type": "string", "description": "Markdown: a text block"}, p["items"]]}
            if f["required"]:
                p["minItems"] = 1
            if f["doc"]:
                p["description"] = f["doc"]
        elif t in ("Markdown", "a title", "text"):
            p = {"type": "string"}
            if f["doc"]:
                p["description"] = f["doc"]
            for l in f["limits"]:
                if l.startswith("at most") and "characters" in l:
                    p["maxLength"] = int(l.split()[2].replace(",", ""))
        elif t == "integer":
            p = {"type": "integer"}
        elif t == "true or false":
            p = {"type": "boolean"}
        elif t[:1].isupper():   # a whole message: its own schema
            p = {"$ref": f"#/$defs/{t}"}
            if f["doc"]:
                p["description"] = f["doc"]
        else:
            p = {"type": "string", "description": (f["doc"] + f" ({t})").strip()}
        if "description" not in p and f["doc"]:
            p["description"] = f["doc"]
        props[f["name"]] = p
        if f["required"]:
            req.append(f["name"])
    s = {"type": "object", "properties": props}
    if req:
        s["required"] = req
    return {"name": m["mcp"], "description": m["doc"], "inputSchema": s}

def cli_help(m):
    lines = [m["usage"], "", m["doc"], ""]
    pos = [f for f in m["fields"] if f["name"] in m["positional"]]
    flags = [f for f in m["fields"] if f["name"] not in m["positional"]]
    def desc(f):
        bits = [f["doc"]] if f["doc"] else []
        if f["type"] in ("Markdown", "a title"):
            bits.append(f["type"] + ".")
        bits += [l[0].upper() + l[1:] + "." for l in f["limits"] if not l.startswith("matches")]
        if f["required"]:
            bits.append("(required)")
        return " ".join(bits)
    if pos:
        lines.append("Arguments:")
        for f in pos:
            if f.get("words"):   # the words are its first block; --blocks adds the rest
                lines.append("  <words>".ljust(26) + "Its words: a text block, first. Markdown.")
            else:
                lines.append(f"  <{f['name']}>".ljust(26) + desc(f))
        lines.append("")
    lines.append("Flags:")
    for f in [g for g in pos if g.get("words")] + flags:
        if f.get("words") and f in pos:
            lines.append(f"  --{f['name']} <file>".ljust(26) + "More blocks after the words, as JSON: tables, charts, a decision. Words or blocks: at least one.")
            continue
        t = f["type"]
        words = t.removeprefix("list of ") in ("Markdown", "a title", "text")
        val = ("<id>" if t.endswith(" id") or " id or " in t else "<text>" if words
               else "<file>" if t.startswith("list of") or t[:1].isupper() else "" if t == "true or false"
               else "<n>" if t == "integer" else "<text>")
        lines.append(f"  --{f['name'].replace('_', '-')} {val}".rstrip().ljust(26) + desc(f))
    lines.append("  --workspace <id>".ljust(26) + "Default: your workspace.")
    lines.append("  --json".ljust(26) + "Print the answer as JSON.")
    lines += ["", f"Also: {m['slash']}" + ("" if "agents" in m["callers"] else "   (people only)")]
    return "\n".join(lines)

ex = next(m for m in calls if m["method"] == "CreatePost")
rows_api = "".join(f"<tr><th scope='row'>{E(m['method'])}</th><td>{E(m['http'])}</td><td><code>{E(m['path'].replace('/v1/workspaces/{workspace}', '…'))}</code></td></tr>" for m in calls)
rows_mcp = "".join(f"<tr><th scope='row'><code>{E(m['mcp'])}</code></th><td>{E(short(m['doc']))}</td><td>{E(inputs_cell(m))}</td></tr>" for m in tools)
rows_cli = "".join(f"<tr><th scope='row'><code>{E(m['cli'][9:])}</code></th><td>{E(short(m['doc']))}</td><td>{'' if 'agents' in m['callers'] else 'people only'}</td></tr>" for m in calls)
helps = "".join(f"<pre class='block'>{E(cli_help(m))}</pre>" for m in calls)
schemas = "".join(f"<pre class='block'>{E(json.dumps(mcp_schema(m), indent=2, ensure_ascii=False))}</pre>" for m in tools)
n_services = len(d["services"])

page = f"""<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Pointman's API, MCP tools and CLI, generated from the schema</title>
<style>
:root{{--bg:#fff;--ink:#1b1b22;--ink2:#46464f;--muted:#6a6a73;--line:#e3e3e8;--code:#f6f6f8;--acc:#2563eb;--acc-soft:#e6efff;--link:#1c5cab}}
@media (prefers-color-scheme: dark){{:root{{--bg:#121317;--ink:#e8e9ee;--ink2:#c2c4cc;--muted:#9a9ca6;--line:#2c2e36;--code:#1a1c22;--acc:#7aa7ff;--acc-soft:#1f2a44;--link:#8db4ff}}}}
*{{box-sizing:border-box}}
body{{margin:0;background:var(--bg);color:var(--ink);font:17px/1.6 ui-sans-serif,-apple-system,"Segoe UI",Roboto,Arial,sans-serif}}
main{{max-width:1000px;margin:0 auto;padding:0 32px 80px}}
header{{padding:40px 0 4px}}
.kicker{{font-size:14px;letter-spacing:.04em;text-transform:uppercase;color:var(--muted);margin:0 0 8px}}
h1{{font-size:38px;line-height:1.15;margin:0 0 12px}}
h2{{font-size:26px;line-height:1.25;margin:48px 0 8px}}
h3{{font-size:18px;margin:24px 0 6px}}
p{{margin:0 0 12px}}
.lead{{font-size:20px;color:var(--ink2);max-width:780px}}
a{{color:var(--link)}}
code{{font:.88em ui-monospace,SFMono-Regular,Menlo,monospace;background:var(--code);border:1px solid var(--line);border-radius:4px;padding:0 4px}}
pre.block{{background:var(--code);border:1px solid var(--line);border-radius:6px;padding:12px 14px;overflow-x:auto;font:13px/1.5 ui-monospace,SFMono-Regular,Menlo,monospace;margin:8px 0;white-space:pre}}
pre.block code{{border:0;padding:0;background:none}}
.cap{{font-size:14px;color:var(--muted);margin:8px 0 0}}
.kpis{{display:grid;grid-template-columns:repeat(4,1fr);gap:14px;margin:20px 0 8px}}
.kpi{{border:1px solid var(--line);border-radius:6px;padding:14px 16px}}
.kpi .v{{font-size:30px;font-weight:700;line-height:1.1}}
.kpi .l{{font-size:14px;color:var(--ink2);margin-top:4px}}
.scroll-x{{overflow-x:auto}}
table{{border-collapse:collapse;width:100%;font-size:15px}}
th,td{{padding:7px 10px;border-bottom:1px solid var(--line);text-align:left;vertical-align:top}}
thead th{{font-size:13px;letter-spacing:.04em;text-transform:uppercase;color:var(--muted);font-weight:650}}
.three{{display:grid;grid-template-columns:1fr;gap:10px}}
details.more{{margin-top:12px}}
details.more summary{{cursor:pointer;min-height:44px;display:flex;align-items:center;font-weight:650}}
@media (max-width:640px){{main{{padding:0 18px 60px}}h1{{font-size:29px}}h2{{font-size:22px}}.lead{{font-size:18px}}.kpis{{grid-template-columns:repeat(2,1fr)}}}}
</style></head><body><main>
<header data-ss-section="top">
<p class="kicker">Pointman · TYPES · design for review · <time datetime="2026-10-23">23 Oct 2026</time></p>
<h1 data-ss-id="top-h1">Pointman's API, MCP tools and CLI, generated from the schema</h1>
<p class="lead" data-ss-id="top-p">Everything here comes from the .proto drafts, made by a first version of our generator. Nothing was written by hand: every web route, MCP tool and CLI command is derived from a method, its resource and its request.</p>
<p class="lead" data-ss-id="top-p2">What I need from you: whether the names and shapes read right, and a yes to step 1.</p>
<div class="kpis" data-ss-id="top-kpis">
<div class="kpi"><div class="v">{n_services}</div><div class="l">Services drafted so far</div></div>
<div class="kpi"><div class="v">{len(calls)}</div><div class="l">Calls, each with all its doors</div></div>
<div class="kpi"><div class="v">{len(tools)}</div><div class="l">MCP tools; the rest are people only</div></div>
<div class="kpi"><div class="v">0</div><div class="l">Lines written per door by hand</div></div>
</div></header>

<section data-ss-section="rules">
<h2 data-ss-id="rules-h2">How each door is made from one method</h2>
<p data-ss-id="rules-p">A method's name says its kind and its resource. The resource's address gives the route. The request's fields and comments give everything a caller types.</p>
<div class="scroll-x"><table data-ss-id="rules-table">
<thead><tr><th>From the schema</th><th>Web API</th><th>MCP</th><th>CLI</th></tr></thead><tbody>
<tr><th scope="row">A create method</th><td>a POST to its list</td><td>a create tool</td><td>a create command</td></tr>
<tr><th scope="row">Get, list, update, delete</th><td>GET, GET the list, PATCH, DELETE</td><td>a tool each</td><td>a command each</td></tr>
<tr><th scope="row">Any other verb</th><td>a POST, with the verb after a colon</td><td>a tool named for it</td><td>a command named for it</td></tr>
<tr><th scope="row">A request field</th><td>path, body or query</td><td>a tool input</td><td>an argument or a flag</td></tr>
<tr><th scope="row">A create or update</th><td>the resource's own fields</td><td>one input each</td><td>the id, then a flag each</td></tr>
<tr><th scope="row">Its comment</th><td>the API docs</td><td>the tool's description</td><td>the command's help</td></tr>
<tr><th scope="row">Who may call</th><td>checked on each call</td><td>agents get only theirs</td><td>shown to who may run it</td></tr>
</tbody></table></div>
<p class="cap" data-ss-id="rules-cap">Ids are wrapped only in the web API's JSON. The MCP tools and the CLI are our own doors, so they take an id as plain text, or a ref like MB-12. An update changes only the fields given. Where a post's blocks go, plain words are a text block.</p>
</section>

<section data-ss-section="example">
<h2 data-ss-id="example-h2">One call through all three doors: create a post</h2>
<p data-ss-id="example-p">The same method, as each kind of caller meets it. The JSON body is protobuf's standard form, as decided.</p>
<h3 data-ss-id="example-h3a">Web API</h3>
<pre class="block" data-ss-id="example-api">POST /v1/workspaces/ws_1/posts

{{"thread": {{"value": "thr_868"}}, "blocks": [{{"text": {{"markdown": "Release 48 is live."}}}}], "replyTo": {{"value": "post_19443"}}}}</pre>
<h3 data-ss-id="example-h3b">MCP tool, as an agent sees it</h3>
<pre class="block" data-ss-id="example-mcp">{E(json.dumps(mcp_schema(ex), indent=2, ensure_ascii=False))}</pre>
<h3 data-ss-id="example-h3c">CLI</h3>
<pre class="block" data-ss-id="example-cli">{E(cli_help(ex))}</pre>
</section>

<section data-ss-section="api">
<h2 data-ss-id="api-h2">Web API: {len(calls)} calls</h2>
<p data-ss-id="api-p">Every route starts <code>/v1/workspaces/{{workspace}}</code>, shown as …</p>
<div class="scroll-x"><table data-ss-id="api-table"><thead><tr><th>Call</th><th>Method</th><th>Route</th></tr></thead><tbody>{rows_api}</tbody></table></div>
</section>

<section data-ss-section="mcp">
<h2 data-ss-id="mcp-h2">MCP: {len(tools)} tools</h2>
<p data-ss-id="mcp-p">Inputs marked * are required. Creating a channel and deleting a post are people only, so agents don't get those tools.</p>
<div class="scroll-x"><table data-ss-id="mcp-table"><thead><tr><th>Tool</th><th>What it does</th><th>Inputs</th></tr></thead><tbody>{rows_mcp}</tbody></table></div>
<details class="more" data-ss-section="mcp-schemas"><summary>Every tool's full input schema</summary>{schemas}</details>
</section>

<section data-ss-section="cli">
<h2 data-ss-id="cli-h2">CLI: {len(calls)} commands, each a slash command too</h2>
<p data-ss-id="cli-p">The group is the resource and the subcommand the verb. Each command is also a slash command: /posts create.</p>
<div class="scroll-x"><table data-ss-id="cli-table"><thead><tr><th>pointman …</th><th>What it does</th><th></th></tr></thead><tbody>{rows_cli}</tbody></table></div>
<details class="more" data-ss-section="cli-help"><summary>Every command's --help</summary>{helps}</details>
</section>

<section data-ss-section="unchecked">
<h2 data-ss-id="unchecked-h2">Not checked</h2>
<ul data-ss-id="unchecked-ul">
<li>Only 8 services are drafted. Runs, machines, extensions, panels and workflows come next.</li>
<li>Answers: what MCP tools reply with, and the CLI's printed form, aren't generated yet.</li>
<li>The generator is a first version (proto/tools/surfaces.py on shipwright/types-design). It derives, it doesn't serve.</li>
</ul></section>
</main></body></html>"""
open(out, "w").write(page)
print("ok", len(calls), len(tools))
