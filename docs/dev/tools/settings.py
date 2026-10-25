"""Build the Settings page from the code: every setting Pointman has, by where it lives (MB-384; docs/dev/config.md,
"Settings docs come from the code"). Each scope has one source, which a test keeps in step with what the code reads:

    yours (app.*)            settings/app.toml, and keys/keys.toml for app.keys.*
    each device's            ios/settings.toml
    the workspace's files    src/messageboard/projects/model.py FIELD_DOCS (and syntax.py's fields)
    each machine's           node/settings.toml
    each extension's         extensions/*/extension.toml [settings]
    themes                   themes/schema.toml, themes/*.toml
    core's environment       src/messageboard/server/settings.py SETTINGS

    uv run python docs/dev/tools/settings.py [--out DIR]

writes DIR/settings/index.html (one self-contained page for Spacesheep) and prints its pages.json entry; build.py
runs it with the rest of the docs, so it's published on every push to main. The page links each source at the
newest commit that changed one of them, so a push that changes no setting builds the same page, byte for byte.
"""

from __future__ import annotations

import argparse
import html
import json
import re
import subprocess
import sys
import tomllib
from pathlib import Path
from typing import NamedTuple

REPO = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(REPO / "src"))

from messageboard.projects import model as projects_model, syntax as projects_syntax  # noqa: E402
from messageboard.server import settings as core_settings  # noqa: E402

GITHUB = "https://github.com/pointman-ai/pointman"
NAME = "settings"
ENTRY = {"name": NAME, "title": "Pointman · Settings", "emoji": "⚙️",
         "description": "Every setting Pointman has, by where it lives, with its default and what it does",
         "source": "docs/dev/tools/settings.py"}
# the files the page is built from: the newest commit that changed one is the page's version
SOURCES = ["src/messageboard/server/settings.py", "settings/app.toml", "keys/keys.toml",
           "src/messageboard/projects/model.py", "src/messageboard/projects/syntax.py", "node/settings.toml",
           "ios/settings.toml", "extensions", "themes", "docs/dev/tools/settings.py"]

YOU, DEVICES, WORKSPACE, MACHINES, EXTENSIONS, THEMES, CORE = (
    "You (every device)", "Your devices", "Workspace files", "Machines (each node)", "Extensions (each machine)",
    "Themes", "Core server")

CSS = r"""
:root{--bg:#fbfbfc;--surface:#fff;--ink:#1c1d21;--muted:#6b6f78;--faint:#9aa0aa;--rule:#e6e7eb;--code:#f3f4f6;
--accent:#4f46e5;--accent-soft:#eef0ff;--th:#f6f7f9;--hit:#fff1b8;--ok:#1f9d63;--ok-soft:#e7f6ee;--warn:#b45309;--warn-soft:#fdf2e3}
@media (prefers-color-scheme:dark){:root{--bg:#111214;--surface:#17181b;--ink:#e8e9ec;--muted:#9ea3ad;--faint:#6b7079;
--rule:#2a2c31;--code:#202227;--accent:#8b8cff;--accent-soft:#23244a;--th:#1c1e22;--hit:#5a4a10;--ok:#3cc185;--ok-soft:#12291f;
--warn:#e59a4c;--warn-soft:#2e2214}}
*{box-sizing:border-box}
html{scroll-behavior:smooth;scroll-padding-top:140px}
body{margin:0;background:var(--bg);color:var(--ink);font:16px/1.55 ui-sans-serif,-apple-system,"Segoe UI",sans-serif}
a{color:var(--accent);text-decoration:none}a:hover{text-decoration:underline}
code,.mono{font:0.88em/1.4 ui-monospace,"SF Mono",Menlo,Consolas,monospace}
code{background:var(--code);padding:.1em .35em;border-radius:5px}
header.top{position:sticky;top:0;z-index:5;background:color-mix(in srgb,var(--bg) 90%,transparent);
backdrop-filter:blur(10px);-webkit-backdrop-filter:blur(10px);border-bottom:1px solid var(--rule)}
.bar{max-width:1100px;margin:0 auto;padding:10px 20px;display:flex;flex-wrap:wrap;gap:8px 10px;align-items:center}
.bar input{flex:1 1 260px;min-width:0;font:inherit;font-size:15px;padding:8px 12px;border-radius:9px;border:1px solid var(--rule);
background:var(--surface);color:var(--ink)}
.bar input:focus{outline:2px solid var(--accent);outline-offset:-1px}
button{font:inherit;font-size:14px;padding:7px 12px;border-radius:9px;border:1px solid var(--rule);background:var(--surface);
color:var(--ink);cursor:pointer;white-space:nowrap}
button:hover{border-color:var(--accent)}button.primary{background:var(--accent);border-color:var(--accent);color:#fff}
.chips{max-width:1100px;margin:0 auto;padding:0 20px 10px;display:flex;flex-wrap:wrap;gap:6px}
.chip{font-size:13px;padding:3px 10px;border-radius:999px;border:1px solid var(--rule);background:var(--surface);color:var(--muted);cursor:pointer}
.chip.on{background:var(--accent-soft);color:var(--accent);border-color:transparent;font-weight:600}
main{max-width:1100px;margin:0 auto;padding:18px 20px 80px}
h1{font-size:2rem;line-height:1.2;margin:.3em 0 .2em;letter-spacing:-.01em}
.lede{color:var(--muted);max-width:80ch;margin:.2em 0 1em}
.stats{display:flex;flex-wrap:wrap;gap:10px;margin:12px 0 22px}
.stat{background:var(--surface);border:1px solid var(--rule);border-radius:6px;padding:8px 14px;font-size:14px;color:var(--muted)}
.stat b{display:block;font-size:20px;color:var(--ink)}
.tier{margin:30px 0 8px;font-size:12px;letter-spacing:.08em;text-transform:uppercase;color:var(--faint);font-weight:700}
details.group{background:var(--surface);border:1px solid var(--rule);border-radius:6px;margin:10px 0;overflow:hidden}
details.group>summary{list-style:none;cursor:pointer;padding:14px 16px;display:flex;gap:12px;align-items:baseline;flex-wrap:wrap}
details.group>summary::-webkit-details-marker,details.key>summary::-webkit-details-marker{display:none}
details.group>summary:hover{background:var(--th)}
.caret{display:inline-block;width:1em;color:var(--faint);transition:transform .15s}
details[open]>summary .caret{transform:rotate(90deg)}
.gtitle{font-weight:700;font-size:17px}
.gpath{color:var(--muted);font-size:13.5px;flex:1 1 0;min-width:0;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.gcount{font-size:13px;color:var(--faint);white-space:nowrap}
.gbody{padding:0 16px 14px;border-top:1px solid var(--rule)}
.meta{display:grid;grid-template-columns:max-content 1fr;gap:4px 14px;font-size:14px;margin:12px 0 10px;color:var(--muted)}
.meta dt{color:var(--faint);font-weight:600}.meta dd{margin:0;color:var(--ink)}
.gnote{font-size:14px;color:var(--muted);margin:6px 0 10px;max-width:85ch}
details.key{border-top:1px solid var(--rule)}
details.key:first-of-type{border-top:none}
details.key>summary{list-style:none;cursor:pointer;padding:9px 4px;display:grid;grid-template-columns:1em minmax(0,1fr) auto;
gap:4px 10px;align-items:baseline}
details.key>summary:hover .kname{color:var(--accent)}
.kn mark{padding:0}
.tier{scroll-margin-top:140px}
.kname{font-family:ui-monospace,"SF Mono",Menlo,Consolas,monospace;font-size:14px;font-weight:600;word-break:break-word}
.kline{grid-column:2/4;font-size:13.5px;color:var(--muted);overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
details.key[open] .kline{display:none}
.kdef{font-size:13px;color:var(--muted);text-align:right;max-width:340px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.kdef code{font-size:12.5px}
.type{font-size:11.5px;font-weight:600;padding:1px 7px;border-radius:999px;background:var(--th);color:var(--muted);margin-left:6px;
vertical-align:1px;font-family:ui-sans-serif,-apple-system,sans-serif}
.kbody{padding:2px 4px 14px calc(1em + 14px);font-size:14.5px}
.kbody p{margin:.3em 0 .7em;max-width:85ch}
.vals{display:flex;flex-wrap:wrap;gap:6px;margin:4px 0 10px}
.val{font:12.5px ui-monospace,"SF Mono",Menlo,monospace;padding:2px 8px;border-radius:6px;background:var(--code);border:1px solid var(--rule)}
.val.def{background:var(--ok-soft);border-color:var(--ok);color:var(--ok);font-weight:600}
.val.def::after{content:" default";font:600 10.5px ui-sans-serif,-apple-system,sans-serif;margin-left:4px}
.kv{display:grid;grid-template-columns:max-content 1fr;gap:4px 14px;font-size:13.5px;color:var(--muted)}
.kv dt{color:var(--faint);font-weight:600}.kv dd{margin:0;color:var(--ink);word-break:break-word}
.badge{font-size:11px;font-weight:700;padding:1px 7px;border-radius:999px;margin-left:6px;vertical-align:1px}
.badge.legacy{background:var(--warn-soft);color:var(--warn)}
.badge.required{background:var(--accent-soft);color:var(--accent)}
.copy{font-size:11.5px;padding:1px 7px;margin-left:6px;border-radius:6px}
mark{background:var(--hit);color:inherit;border-radius:3px;padding:0 1px}
.hidden{display:none!important}
.empty{color:var(--muted);padding:30px 0;text-align:center}
.keys-help{font-size:12.5px;color:var(--faint);margin-left:auto}
.keys-help kbd{font:11.5px ui-monospace,Menlo,monospace;border:1px solid var(--rule);border-bottom-width:2px;border-radius:4px;padding:0 4px;background:var(--surface)}
footer{color:var(--faint);font-size:13px;margin-top:40px;border-top:1px solid var(--rule);padding-top:14px}
@media (max-width:640px){.gpath{display:none}.gcount{margin-left:auto}.kdef{display:none}.keys-help{display:none}details.key>summary{grid-template-columns:1em minmax(0,1fr)}
.kline{grid-column:2/3}.gcount{margin-left:0}}
"""

JS = r"""
const $ = s => document.querySelector(s), $$ = s => [...document.querySelectorAll(s)];
const esc = s => String(s).replace(/[&<>"]/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;'}[c]));
let tier = '';
$$('details.key').forEach(k => k.dataset.text = k.textContent.toLowerCase());
function setAll(open) {
  $$('details.group, details.key').forEach(d => { if (!d.classList.contains('hidden')) d.open = open; });
  $('#toggle').textContent = open ? 'Collapse all' : 'Expand all';
  $('#toggle').classList.toggle('primary', !open);
}
function filter() {
  const words = $('#q').value.trim().toLowerCase().split(/\s+/).filter(Boolean);
  const re = words.length ? new RegExp('(' + words.map(w => w.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')).join('|') + ')', 'ig') : null;
  let shown = 0;
  $$('details.group').forEach(g => {
    const inTier = !tier || g.dataset.tier === tier;
    const title = g.querySelector('summary').textContent.toLowerCase();
    const whole = words.length && words.every(w => title.includes(w));
    let hits = 0;
    g.querySelectorAll('details.key').forEach(k => {
      const ok = inTier && (whole || words.every(w => k.dataset.text.includes(w)));
      k.classList.toggle('hidden', !ok);
      const kn = k.querySelector('.kn');
      kn.innerHTML = re && ok ? esc(kn.dataset.raw).replace(re, '<mark>$1</mark>') : esc(kn.dataset.raw);
      if (ok) hits++;
    });
    g.classList.toggle('hidden', !hits);
    if (words.length && hits) g.open = true;
    shown += hits;
  });
  $$('section.tierblock').forEach(t => t.classList.toggle('hidden', !t.querySelector('details.group:not(.hidden)')));
  $('#empty').classList.toggle('hidden', shown > 0);
}
function openHash() {
  const el = location.hash && document.getElementById(decodeURIComponent(location.hash.slice(1)));
  if (!el) return;
  for (let p = el; p; p = p.parentElement) if (p.tagName === 'DETAILS') p.open = true;
  el.scrollIntoView({block: 'start'});
}
$('#q').addEventListener('input', filter);
$('#toggle').addEventListener('click', () => setAll($('#toggle').textContent === 'Expand all'));
$('#chips').addEventListener('click', e => {
  const c = e.target.closest('.chip'); if (!c) return;
  tier = c.dataset.tier; $$('.chip').forEach(x => x.classList.toggle('on', x === c)); filter();
});
document.addEventListener('click', e => {
  const b = e.target.closest('[data-copy]'); if (!b) return;
  e.preventDefault();
  navigator.clipboard.writeText(b.dataset.copy).then(() => { b.textContent = 'Copied'; setTimeout(() => b.textContent = 'Copy', 1200); });
});
document.addEventListener('keydown', e => {
  if (e.target === $('#q')) { if (e.key === 'Escape') { $('#q').value = ''; filter(); $('#q').blur(); } return; }
  if (e.metaKey || e.ctrlKey || e.altKey) return;
  if (e.key === '/') { e.preventDefault(); $('#q').focus(); }
  else if (e.key === 'e') setAll(true);
  else if (e.key === 'c') setAll(false);
});
window.addEventListener('hashchange', openHash);
openHash();
"""


# ---- reading the sources -----------------------------------------------------------------------------------------

def read(rel: str) -> str:
    return (REPO / rel).read_text(encoding="utf-8")


def line_of(rel: str, pattern: str) -> int | None:
    """The first line of a file a regex matches, for a link to it."""
    for n, line in enumerate(read(rel).splitlines(), 1):
        if re.search(pattern, line):
            return n
    return None


def key(name: str, type_: str, doc: str, source: list, **more) -> dict:
    """One setting, as the page draws it: source is [(path, line or None)]; more takes default, default_doc,
    values, set, required, debug, hidden."""
    out = {"key": name, "type": type_, "doc": doc, "source": [s for s in source if s[0]]}
    out.update({k: v for k, v in more.items() if v not in (None, "", (), [], False) or k == "default"})
    if "default" in more and more["default"] is None:
        del out["default"]
    return out


def group(id_: str, tier: str, emoji: str, title: str, path: str, how: str, keys: list, notes: str = "") -> dict:
    return {"id": id_, "tier": tier, "emoji": emoji, "title": title, "path": path, "how": how, "notes": notes,
            "keys": keys}


def example(k) -> str:
    """A value to show in `pointman config update`'s example: another than the default."""
    if k.type == "enum":
        return next(v for v in k.values if v != k.default)
    if k.type == "bool":
        return "false" if k.default else "true"
    if k.type == "handles":
        return "scene,thumbs"
    if k.type == "number":
        return "0.8"
    if k.type == "theme":
        return "miami"
    if k.type == "keys":
        return "ctrl+cmd+d" if k.default else "shift+cmd+e"
    if k.type == "sections":
        return "todos,needs_you,done"
    if k.type == "enums":
        return ",".join(k.values)
    if k.type == "channel_groups":
        return """'[{"name": "Work", "channels": [3, 5]}]'"""
    return "…"


def takes(k) -> str | None:
    """What a number or theme key takes, as the page says it."""
    if k.type == "number" and k.min is not None:
        return f"{k.min:g} to {k.max:g}"
    if k.type == "theme":
        return "auto, or a theme's id"
    if k.type == "keys":
        return "keys, like cmd+d, opt+cmd+up or ctrl+w>h ([] for none): keys/keys.toml has the format"
    if k.type == "sections":
        return "Today's sections in order: rings, needs_you, todos, done, or ext:<extension>/<id>"
    if k.type == "enums":
        return f"any of {', '.join(k.values)}, in order, each once ([] for none)"
    if k.type == "channel_groups":
        return ("groups in order, each [[sidebar.groups]] with its name, channels (their ids) and folded; "
                "JSON on the command line")
    return None


class AppSetting(NamedTuple):
    """One of settings/app.toml's, or an app.keys.* from keys/keys.toml."""
    key: str
    type: str
    default: object
    doc: str
    values: tuple = ()
    min: float | None = None
    max: float | None = None
    source: tuple = ("", None)


def app_settings() -> list[AppSetting]:
    """Your app settings as the clients know them (James, thread 649 [7053]: core keeps no list): settings/app.toml's,
    then one app.keys.<id> per action in keys/keys.toml."""
    out = []
    src = "settings/app.toml"
    for s in tomllib.loads(read(src))["setting"]:
        out.append(AppSetting(s["key"], s["type"], s["default"], s["doc"], tuple(s.get("values", ())), s.get("min"),
                              s.get("max"), (src, line_of(src, rf'key = "{re.escape(s["key"])}"'))))
    src = "keys/keys.toml"
    for a in tomllib.loads(read(src))["action"]:
        out.append(AppSetting(f"app.keys.{a['id']}", "keys", a["keys"], f"{a['name']}: {a['doc']}.",
                              source=(src, line_of(src, rf'id = "{re.escape(a["id"])}"'))))
    return out


def you() -> list[dict]:
    keys = [key(k.key, k.type, k.doc, [k.source],
                default=k.default, values=list(k.values) or ([True, False] if k.type == "bool" else None),
                takes=takes(k), set=f"pointman config update --values {k.key}={example(k)}") for k in app_settings()]
    return [group("app", YOU, "🧑", "App settings", "core, with a copy in `~/.config/pointman/app.toml`",
                  "`pointman config update --values <key>=<value>`, app.toml, or the apps' settings", keys,
                  "Kept in core, the same on every device of yours; each machine whose key you approved keeps app.toml "
                  "in step both ways. The apps and the CLI check a value against this list before they send it (core "
                  "stores them as they come), so an unknown key or a value one doesn't take is an error, not ignored.")]


def from_toml(rel: str, tier: str) -> list[dict]:
    """ios/settings.toml or node/settings.toml: [[group]]s of [[group.setting]]s."""
    data = tomllib.loads(read(rel))
    out = []
    for g in data["group"]:
        keys = []
        for s in g["setting"]:
            src = s.get("source", "")
            literal = re.sub(r"<[^>]*>.*", "", s["key"]).strip("-")
            line = line_of(src, '"' + re.escape(literal)) if src and literal else None
            keys.append(key(s["key"], s["type"], s["doc"], [(src, line)], default=s.get("default"),
                            default_doc=s.get("default_doc"), values=s.get("values"), required=s.get("required"),
                            debug=s.get("debug"), hidden=s.get("hidden"),
                            platforms=", ".join(s.get("platforms", []))))
        out.append(group(g["id"], tier, g.get("emoji", ""), g["title"], g.get("path", ""), g.get("how", ""), keys,
                         g.get("notes", "")))
    return out


FILE_TYPES = {"str": "string", "member": "@handle", "members": "@handles", "ref": "slug or ref", "refs": "slugs or refs",
              "strs": "list", "date": "date", "number": "number", "duration": "duration", "table": "table",
              "states": "list of {name, category}"}


def workspace_files() -> list[dict]:
    model, syn = "src/messageboard/projects/model.py", "src/messageboard/projects/syntax.py"
    docs = projects_model.FIELD_DOCS

    def fields(table: str, header: str, types: dict, rel: str, dict_name: str) -> list[dict]:
        start = line_of(rel, rf"^{dict_name}\b")
        out = []
        for name, t in types.items():
            at = None
            if start:
                lines = read(rel).splitlines()
                at = next((start + i for i, ln in enumerate(lines[start - 1:]) if f'"{name}":' in ln), None)
            out.append(key(f"{header}.{name}", FILE_TYPES.get(t, t), docs[table][name], [(rel, at)],
                           required=docs[table][name].endswith("Required.")))
        return out

    ws = (fields("team", "[team.<slug>]", projects_syntax.TEAM_FIELDS, syn, "TEAM_FIELDS")
          + fields("initiative", "[initiative.<slug>]", projects_syntax.INITIATIVE_FIELDS, syn, "INITIATIVE_FIELDS")
          + fields("kind", "[kind.<name>]", projects_syntax.KIND_FIELDS, syn, "KIND_FIELDS"))
    pf = (fields("project", "[project]", projects_model.PROJECT_FIELDS, model, "PROJECT_FIELDS")
          + fields("milestone", "[milestone.<slug>]", projects_model.MILESTONE_FIELDS, model, "MILESTONE_FIELDS")
          + fields("item", "[epic|task.<slug>]", projects_model.ITEM_FIELDS, model, "ITEM_FIELDS"))
    strict = ("Strict TOML: an unknown table or field is an error with a did-you-mean, and a tool's own fields go under "
              "`x.<tool>`. Dates are unquoted (`2026-10-31`), durations `<n>d` or `<n>w`.")
    return [group("workspace-file", WORKSPACE, "🏢", "Workspace file (projects.toml)",
                  "core: `GET`/`PUT /v1/workspaces/{ws}/projects.toml`",
                  "`pointman projects apply`, or the workspace's projects.toml", ws,
                  strict + " It holds `[team.*]`, `[initiative.*]` and `[kind.*]`; a kind changes or adds to the "
                  "built-in task, bug, feature, epic, project and initiative."),
            group("project-file", WORKSPACE, "📋", "Project files (<KEY>.toml)",
                  "core: `GET`/`PUT /v1/workspaces/{ws}/projects/{KEY}/toml`",
                  "`pointman projects apply`, or update_project_file", pf,
                  strict + " `[project.<github|linear|jira>]` tables say how the project is mirrored; their keys are "
                  "the tool's (extensions/<tool>/tracker.toml). Removing an item's table drops it (not_planned).")]


SCHEMA_TYPES = {"string": "string", "number": "number", "integer": "int", "boolean": "bool", "array": "list",
                "object": "table"}


def extensions() -> list[dict]:
    out = []
    for manifest in sorted((REPO / "extensions").glob("*/extension.toml")):
        rel = manifest.relative_to(REPO).as_posix()
        data = tomllib.loads(manifest.read_text(encoding="utf-8"))
        ext = data["extension"]
        props = (data.get("settings") or {}).get("properties") or {}
        if not props:
            continue
        keys = []
        for name, p in props.items():
            limits = ", ".join(f"{w} {p[k]}" for k, w in (("minimum", "at least"), ("maximum", "at most")) if k in p)
            doc = ": ".join(x for x in (p.get("title"), p.get("description")) if x)
            doc = doc if not doc or doc.endswith(".") else doc + "."
            full = f"node.extensions.{ext['id']}.{name}"
            keys.append(key(full, "enum" if "enum" in p else SCHEMA_TYPES.get(p.get("type"), p.get("type", "")), doc,
                            [(rel, line_of(rel, rf"^\[settings\.properties\.{re.escape(name)}\]"))],
                            default=p.get("default"), values=p.get("enum"), takes=limits,
                            set=f"pointman config set {full} …"))
        out.append(group(f"ext-{ext['id']}", EXTENSIONS, "🧩", ext["name"],
                         f"`~/.config/pointman/extensions/{ext['id']}/config.toml` on each machine",
                         f"`pointman config set node.extensions.{ext['id']}.<key> <value>`, or edit the file", keys,
                         (ext.get("summary") or "") + " The file is checked against these when the extension starts: an "
                         "unknown key or a bad value keeps it from starting, and node health says which. An edit "
                         "restarts it."))
    return out


def themes() -> list[dict]:
    rel = "themes/schema.toml"
    schema = tomllib.loads(read(rel))
    out = []
    for section, body in schema.items():
        if not isinstance(body, dict):
            continue
        subs = [(f"{section}.{k}", v) for k, v in body.items() if isinstance(v, dict) and "keys" in v] \
            if section == "layer" else [(section, body)]
        for name, table in subs:
            entries = table.get("keys", table if section == "file" else {})
            keys = []
            for k, spec in entries.items():
                if not isinstance(spec, dict):
                    continue
                limits = ", ".join(f"{w} {spec[x]}" for x, w in (("min", "at least"), ("max", "at most")) if x in spec)
                doc = spec.get("doc", "")
                where = (rel, line_of(rel, rf"^(keys\.)?{re.escape(k)}\s*=") if section == "file" else None)
                if section != "file":
                    start = line_of(rel, rf"^\[{re.escape(name)}\]")
                    lines = read(rel).splitlines()
                    at = next((start + i for i, ln in enumerate(lines[start - 1:]) if ln.startswith(f"keys.{k} ")), None)
                    where = (rel, at)
                shown = f"[{name}].{k}" if section != "layer" else f"[[scene.layer]] kind = \"{name[6:]}\": {k}"
                keys.append(key(shown, spec.get("type", ""), (doc + "." if doc and not doc.endswith(".") else doc),
                                [where], default=spec.get("default"), values=spec.get("values"),
                                required=spec.get("required"), takes=limits))
            if keys:
                note = table.get("doc", "")
                if table.get("required"):
                    note = (note + ". " if note else "") + "Every theme file has it"
                out.append(group(f"theme-{name.replace('.', '-')}", THEMES, "🎨",
                                 f"Theme [{name}]" if section != "layer" else f"Theme scene layer: {name[6:]}",
                                 "`themes/<id>.toml`, and your own in `~/.config/pointman/themes/`",
                                 "Edit the file; `pointman themes check` checks it", keys,
                                 (note + "." if note and not note.endswith(".") else note)))
    files = [f for f in (REPO / "themes").glob("*.toml") if f.name != "schema.toml"]
    built_in = sorted(((tomllib.loads(f.read_text(encoding="utf-8")).get("theme", {}), f) for f in files),
                      key=lambda tf: (tf[0].get("order", 100), tf[1].stem))     # as the picker has them
    listed = []
    for t, f in built_in:
        doc = ": ".join(x for x in (t.get("name"), t.get("summary")) if x)
        listed.append(key(t.get("id", f.stem), t.get("scheme", ""), doc if doc.endswith(".") else doc + ".",
                          [(f.relative_to(REPO).as_posix(), None)], unlock=t.get("unlock")))
    if listed:
        out.insert(0, group("themes-builtin", THEMES, "🖼️", "Built-in themes", "`themes/*.toml`",
                            "Pick one in Settings › Theme", listed))
    return out


def core() -> list[dict]:
    """Core's environment, each with where it's defined and the files that read it (by its quoted name)."""
    texts = {f.relative_to(REPO).as_posix(): f.read_text(encoding="utf-8")
             for f in sorted((REPO / "src/messageboard").rglob("*.py"))}
    texts = {rel: text for rel, text in texts.items()
             if not rel.endswith(("server/settings.py", "/env.py")) and "/extensions/sdk/" not in rel}
    reads = {s.name: [(rel, None) for rel, text in texts.items() if f'"{s.name}"' in text]
             for s in core_settings.SETTINGS}
    defined = "src/messageboard/server/settings.py"
    out = []
    for gid, title in core_settings.GROUPS.items():
        keys = []
        for s in core_settings.SETTINGS:
            if s.group != gid:
                continue
            values = list(s.values) or (["1", "true", "yes", "on", "0", "false", "no", "off"] if s.type == "bool" else None)
            doc = s.doc + (f" Read by {s.reader}." if s.reader else "")
            keys.append(key(s.env_name, s.type, doc, [(defined, line_of(defined, rf'S\("{re.escape(s.name)}"'))]
                            + reads.get(s.name, []), default=s.default if s.default not in (None, "") else None,
                            default_doc=s.default_doc or ("off" if s.type == "bool" else ""), values=values))
        out.append(group(f"core-{gid}", CORE, "🖥️", f"Environment: {title}",
                         "core's environment: the server's `.env` (deploy/.env), or compose's",
                         "Set it and restart core", keys,
                         "Each `POINTMAN_<NAME>` can also be given as `MB_<NAME>` or `DAILIES_<NAME>`; the OTEL_* names "
                         "are OpenTelemetry's own." if gid == "process" else ""))
    return out


# ---- the page ----------------------------------------------------------------------------------------------------

def esc(s) -> str:
    return html.escape(str(s), quote=True)


def md(s) -> str:
    return re.sub(r"`([^`]+)`", r"<code>\1</code>", esc(s or ""))


def plain(s) -> str:
    return str(s or "").replace("`", "")


def show(v) -> str:
    if isinstance(v, bool):
        return "true" if v else "false"
    return v if isinstance(v, str) else json.dumps(v, ensure_ascii=False, separators=(", ", ": "))


def slug(s: str) -> str:
    """An anchor: `[team.<slug>].title` → team.slug.title."""
    s = re.sub(r"[^a-z0-9._-]+", "-", s.lower())
    return re.sub(r"-*\.-*", ".", re.sub(r"-{2,}", "-", s)).strip("-.")


class Page:
    def __init__(self, commit: str, index: str = ""):
        self.commit, self.index = commit, index
        self.seen: set[str] = set()

    def ssid(self, s: str) -> str:
        """A unique kebab-case data-ss-id, for Spacesheep's comments and Add to Chat."""
        base = re.sub(r"[^a-z0-9]+", "-", s.lower()).strip("-")
        out, n = base, 2
        while out in self.seen:
            out, n = f"{base}-{n}", n + 1
        self.seen.add(out)
        return out

    def link(self, path: str, line: int | None) -> str:
        label = path + (f":{line}" if line else "")
        return (f'<a href="{GITHUB}/blob/{self.commit}/{esc(path)}{f"#L{line}" if line else ""}" target="_blank" '
                f'rel="noopener"><code>{esc(label)}</code></a>')

    def key_html(self, g: dict, k: dict) -> str:
        has_def = "default" in k
        d = show(k["default"]) if has_def else ""
        values = k.get("values") or []
        chips = "".join(f'<span class="val{" def" if has_def and show(v) == d else ""}">{esc(show(v))}</span>'
                        for v in values)
        if has_def:
            default = f"<code>{esc(d)}</code>"
        elif k.get("default_doc"):
            default = md(k["default_doc"])
        else:
            default = '<span style="color:var(--faint)">none</span>'
        rows = [("Type", esc(k.get("type", ""))), ("Default", default)]
        for label, name in (("Takes", "takes"), ("Earned by", "unlock"), ("On", "platforms")):
            if k.get(name):
                rows.append((label, esc(k[name])))
        if k.get("set"):
            rows.append(("Set it", f'<code>{esc(k["set"])}</code><button class="copy" data-copy="{esc(k["set"])}">'
                                   'Copy</button>'))
        if k.get("source"):
            rows.append(("Source", "<br>".join(self.link(p, n) for p, n in k["source"])))
        badges = (('<span class="badge required">required</span>' if k.get("required") else "")
                  + ('<span class="badge legacy">debug builds</span>' if k.get("debug") else "")
                  + ('<span class="badge legacy">hidden</span>' if k.get("hidden") else ""))
        dl = "".join(f"<dt>{a}</dt><dd>{b}</dd>" for a, b in rows)
        summary_default = ("default <code>" + esc(d) + "</code>" if has_def and d != "" else "")
        return (f'<details class="key" id="k-{slug(g["id"] + "--" + k["key"])}" '
                f'data-ss-id="{self.ssid("key-" + g["id"] + "-" + k["key"])}">\n'
                f'<summary><span class="caret">›</span><span class="kname"><span class="kn" data-raw="{esc(k["key"])}">'
                f'{esc(k["key"])}</span><span class="type">{esc(k.get("type", ""))}</span>{badges}</span>\n'
                f'<span class="kdef">{summary_default}</span>\n'
                f'<span class="kline">{esc(plain(k.get("doc")))}</span></summary>\n'
                f'<div class="kbody"><p>{md(k.get("doc"))}</p>{"<div class=vals>" + chips + "</div>" if chips else ""}'
                f'<dl class="kv">{dl}</dl></div></details>')

    def group_html(self, g: dict) -> str:
        meta = "".join(f"<dt>{a}</dt><dd>{md(b)}</dd>" for a, b in (("Lives in", g.get("path")), ("How", g.get("how")))
                       if b)
        n = len(g["keys"])
        return (f'<details class="group" id="g-{slug(g["id"])}" data-ss-id="{self.ssid("group-" + g["id"])}" '
                f'data-tier="{esc(g["tier"])}">\n'
                f'<summary><span class="gtitle"><span class="caret">›</span> {esc(g.get("emoji", ""))} {esc(g["title"])}'
                f'</span>\n<span class="gpath mono">{esc(plain(g.get("path")))}</span><span class="gcount">{n} '
                f'setting{"" if n == 1 else "s"}</span></summary>\n<div class="gbody">'
                f'{"<dl class=meta>" + meta + "</dl>" if meta else ""}'
                f'{"<p class=gnote>" + md(g["notes"]) + "</p>" if g.get("notes") else ""}\n'
                + "\n".join(self.key_html(g, k) for k in g["keys"]) + "</div></details>")

    def html(self, groups: list[dict]) -> str:
        tiers = list(dict.fromkeys(g["tier"] for g in groups))
        chips = '<span class="chip on" data-tier="">All</span>' + "".join(
            f'<span class="chip" data-tier="{esc(t)}">{esc(t)}</span>' for t in tiers)
        body = "".join(
            f'<section class="tierblock" data-ss-id="{self.ssid("section-" + t)}" data-ss-section data-tier="{esc(t)}">'
            f'<h2 class="tier" id="t-{slug(t)}" data-ss-id="{self.ssid("heading-" + t)}">{esc(t)}</h2>\n'
            + "\n".join(self.group_html(g) for g in groups if g["tier"] == t) + "</section>\n" for t in tiers)
        n = sum(len(g["keys"]) for g in groups)
        stats = (f'<div class="stat"><b>{n}</b>settings</div><div class="stat"><b>{len(groups)}</b>places they live</div>'
                 f'<div class="stat"><b><a href="{GITHUB}/commit/{self.commit}" target="_blank" rel="noopener">'
                 f'{self.commit[:8]}</a></b>built from</div>')
        sources = ", ".join(f"<code>{esc(s)}</code>" for s in SOURCES if s != ENTRY["source"])
        return f"""<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Pointman settings</title><style>{CSS}</style></head>
<body>
<header class="top"><div class="bar">
<input id="q" type="search" placeholder="Search settings: key, default or what it does" autocomplete="off" aria-label="Search settings">
<button id="toggle" class="primary">Expand all</button>
<span class="keys-help"><kbd>/</kbd> search · <kbd>e</kbd> expand all · <kbd>c</kbd> collapse all</span>
</div><div class="chips" id="chips">{chips}</div></header>
<main>
<section data-ss-id="section-intro" data-ss-section>
<h1 data-ss-id="title">⚙️ Pointman settings</h1>
<p class="lede" data-ss-id="lede">Every setting Pointman has, by where it lives: yours (on every device), each device's,
the workspace's files, each machine's, each extension's, themes and core's. Open one to see its default, the values it
takes and where it's read. Search finds a key, a default or what it does.</p>
<div class="stats" data-ss-id="stats">{stats}</div>
</section>
{body}
<p id="empty" class="empty hidden">No setting matches that.</p>
<footer data-ss-id="footer">Built from the code on every push to main (<code>docs/dev/tools/settings.py</code>), from
{sources}. Tests fail when the code reads a setting these don't list. Left out: content and commands (channels,
threads, layouts, slash commands, approvals) and state the apps keep (window frames, drafts).{
f' Part of the <a href="{esc(self.index)}">Pointman developer docs</a>.' if self.index else ""}</footer>
</main>
<script>{JS}</script>
</body></html>
"""


def version() -> str:
    """The newest commit that changed a source of the page (HEAD's when git can't say)."""
    out = subprocess.run(["git", "log", "-1", "--format=%H", "--", *SOURCES], cwd=REPO, capture_output=True, text=True)
    return out.stdout.strip() or subprocess.run(["git", "rev-parse", "HEAD"], cwd=REPO, capture_output=True,
                                                text=True).stdout.strip()


def groups() -> list[dict]:
    return (you() + from_toml("ios/settings.toml", DEVICES) + workspace_files()
            + from_toml("node/settings.toml", MACHINES) + extensions() + themes() + core())


def build(out: Path, index: str = "") -> dict:
    """Writes out/settings/index.html, linking back to the docs' index at `index` (build.py's URL for it);
    returns its pages.json entry."""
    page = out / NAME / "index.html"
    page.parent.mkdir(parents=True, exist_ok=True)
    page.write_text(Page(version(), index).html(groups()), encoding="utf-8")
    return dict(ENTRY)


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", type=Path, default=REPO / "docs/dev/tools/out")
    entry = build(ap.parse_args().out)
    print(json.dumps(entry, ensure_ascii=False))


if __name__ == "__main__":
    main()
