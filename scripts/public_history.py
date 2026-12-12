#!/usr/bin/env python3
"""The public history: main's commits rewritten once by git filter-repo, with the cuts below, then checked.

    scripts/public_history.py <mirror clone> <private values file> <out.git>

<mirror clone> is read only: it's copied to <out.git> (which must not exist) and rewritten there. Nothing is pushed
and <out.git> gets no remote. Needs git-filter-repo on the PATH (pip install git-filter-repo) and gitleaks for its
last check (skipped, and said so, without it).

The private values file is never committed. Its sections, each line in git filter-repo's --replace-text form
(`old==>new`, `regex:old==>new`) except [mailmap]'s, which are .mailmap lines:

    [mailmap]
    Ada Lovelace <12345+ada@users.noreply.github.com> <ada@example.com>
    [replace]                                # every file and every commit message
    regex:\\b192\\.0\\.2\\.==>198.51.100.
    [replace extensions/example/tracker.toml] # only in every version of that path (fnmatch)
    Example Client==>Acme
"""

import fnmatch
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile

KEEP = "refs/heads/main"     # every other ref (branches, tags, refs/pull/*) is dropped
CUT = [                      # gone from every commit: a folder ends in /, glob: lines are filter-repo globs
    "glob:docs/dev/security-review-2026-10-0*.md",   # attack paths
    "bench/results/transcripts/",                    # session logs naming a home folder
    "node/target-main/",                             # build output committed once (266 MB)
    # the hosted service: its servers, its own code (api.pointman.ai, console.pointman.ai) and what tests or builds
    # only them. The local install reads none of them; tests that need them are named test_hosted_*
    "deploy/", "src/messageboard/cloud/", "console/", "bench/search/", "docs/dev/hosted-import.md",
    "docs/dev/relays.md", "glob:tests/test_hosted_*.py", ".github/workflows/cluster-images.yml",
    ".github/workflows/hosted-images.yml",
    *(f"tests/test_{t}.py" for t in ("cells", "cells_import", "cells_storage", "cloud", "cloud_billing",   # the names
                                     "cloud_relays", "github_shared", "google_shared", "marketplace",      # they had
                                     "search_service", "typed_relays")),                                   # before
]
NAMES = [   # what names cut code without its path, as extended regexps: an import, a package, a workflow, a test
    r"messageboard[.]cloud([^A-Za-z0-9_]|$)", r"from messageboard import (.*[^A-Za-z0-9_])?cloud([^A-Za-z0-9_]|$)",
    r"pointman-console", r"hosted[- ]images", r"(^|[^A-Za-z0-9_])test_hosted_",
]   # (git grep -E is POSIX's: no \b)
ALLOWED = {   # (tip file, text on its line): why it may name a cut path
    (".gitignore", "bench/results/transcripts/"): "the bench writes transcripts there at runtime: kept out of git",
    ("ios/MessageBoardTests/RenderTests.swift", "unless deploy/router changed"): "a post's text in a fixture",
    ("macos/MessageBoardMacTests/MacAppTests.swift", "unless deploy/router changed"): "a post's text in a fixture",
    ("bench/agents/harness.py", "bench/results/transcripts/"): "where it writes its transcripts at runtime",
    ("bench/agents/spawning.py", "bench/results/transcripts/"): "where it writes its transcripts at runtime",
    ("src/messageboard/server/github_evidence.py", '"title": "deploy/push.sh"'):
        "the label core puts on evidence of its own repo's deploys: data, not a file it reads",
}
CUT_BLOBS = [   # gone from every commit, under any path: a file's old versions whose newest is a stand-in that stays
    "3fc49f09c5e80a8be554999b6a8c200d880c1c0e", "613a1689702ed153997bf0dbba493d90244e0626",
    "2e10be8852bfce530197567e530e9c5e7afca127",   # ios/MessageBoardTests/Panes/trace-17856.json before daa07cd4c: a real trace
]


def git(repo, *args, **kw):
    return subprocess.run(["git", "-C", repo, *args], check=True, capture_output=True, text=True, **kw).stdout


def private(path):
    """The values file's sections: {"mailmap": [lines], "replace": [lines], "replace <glob>": [lines]}."""
    sections, cur = {}, None
    with open(path, encoding="utf-8") as f:
        lines = f.read().splitlines()
    for line in lines:
        if re.fullmatch(r"\[(mailmap|replace(?: \S+)?)\]", line):
            cur = sections.setdefault(line[1:-1], [])
        elif line.strip() and not line.lstrip().startswith("#"):
            if cur is None:
                sys.exit(f"{path}: a line before any section")
            cur.append(line)
    return sections


def rules(lines):
    """--replace-text lines as (regex, replacement) pairs, bytes."""
    out = []
    for line in lines:
        old, _, new = line.partition("==>")
        rx = old[6:] if old.startswith("regex:") else re.escape(old)
        out.append((re.compile(rx.encode()), (new if "==>" in line else "***REMOVED***").encode()))
    return out


# Run by filter-repo for every file in every commit: the [replace] rules everywhere, a path's own rules on it
CALLBACK = """
import fnmatch, json, os, re
if "rules" not in value.data:
    spec = json.load(open(os.environ["PUBLIC_HISTORY_RULES"]))
    value.data["rules"] = [(g, [(re.compile(o.encode()), n.encode()) for o, n in rs]) for g, rs in spec]
    value.data["done"] = {}
if blob_id in value.data["done"].get(filename, {}):
    return (filename, mode, value.data["done"][filename][blob_id])
mine = [r for g, rs in value.data["rules"] if g == "*" or fnmatch.fnmatch(filename.decode(), g) for r in rs]
new_id = blob_id
if mine and mode != b"160000":
    data = value.get_contents_by_identifier(blob_id)
    if not value.is_binary(data):
        new = data
        for rx, rep in mine:
            new = rx.sub(lambda m: rep, new)
        if new != data:
            new_id = value.insert_file_with_contents(new)
value.data["done"].setdefault(filename, {})[blob_id] = new_id
return (filename, mode, new_id)
"""


def rewrite(src, values, out, tmp):
    git(".", "clone", "--quiet", "--mirror", "--no-local", src, out)
    refs = git(out, "for-each-ref", "--format=%(refname)").split()
    git(out, "update-ref", "--stdin", input="".join(f"delete {r}\n" for r in refs if r != KEEP))
    git(out, "remote", "remove", "origin")
    sections = private(values)
    spec = [(g.partition(" ")[2] or "*", [(rx.pattern.decode(), rep.decode()) for rx, rep in rules(ls)])
            for g, ls in sections.items() if g.startswith("replace")]
    files = {"cuts": "\n".join(CUT), "blobs": "\n".join(CUT_BLOBS), "mailmap": "\n".join(sections.get("mailmap", [])),
             "message": "\n".join(sections.get("replace", [])), "rules.json": json.dumps(spec),
             "callback.py": CALLBACK}
    for name, text in files.items():
        with open(f"{tmp}/{name}", "w") as f:
            f.write(text + "\n")
    subprocess.run(["git", "filter-repo", "--force", "--invert-paths", "--paths-from-file", f"{tmp}/cuts",
                    "--strip-blobs-with-ids", f"{tmp}/blobs",
                    "--mailmap", f"{tmp}/mailmap", "--replace-message", f"{tmp}/message",
                    "--file-info-callback", f"{tmp}/callback.py"],
                   cwd=out, check=True, env={**os.environ, "PUBLIC_HISTORY_RULES": f"{tmp}/rules.json"})
    return sections


def cut(path):
    return any(fnmatch.fnmatch(path, c[5:]) if c.startswith("glob:") else
               (path.startswith(c) if c.endswith("/") else path == c) for c in CUT)


def blobs(repo, ref):
    """Every blob in ref's history: {sha: set(paths)}."""
    out = {}
    for line in git(repo, "rev-list", "--objects", ref).splitlines():
        sha, _, path = line.partition(" ")
        if path:
            out.setdefault(sha, set()).add(path)
    return out


def hits(repo, shas, regexes):
    """How many of these objects (blobs or commits) match each regex."""
    counts = [0] * len(regexes)
    cat = subprocess.Popen(["git", "-C", repo, "cat-file", "--batch"], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    for sha in shas:
        cat.stdin.write(f"{sha}\n".encode())
        cat.stdin.flush()
        size = int(cat.stdout.readline().split()[2])
        data = cat.stdout.read(size + 1)
        for i, rx in enumerate(regexes):
            counts[i] += bool(rx.search(data))
    cat.stdin.close()
    cat.wait()
    return counts


def check(src, out, sections):
    """Numbers only: a private value is never printed, only which kind of rule it is and how often it's left."""
    def size(repo):
        return int(re.search(r"size-pack: (\d+)", git(repo, "count-objects", "-v"))[1]) // 1024

    ok = True

    def say(what, value, good=True):
        nonlocal ok
        ok &= good
        print(f"{'ok ' if good else 'BAD'} {what}: {value}")

    say("refs", " ".join(git(out, "for-each-ref", "--format=%(refname)").split()),
        git(out, "for-each-ref", "--format=%(refname)").split() == [KEEP])
    say("remotes", git(out, "remote").split() or "none", not git(out, "remote").strip())
    n_src, n_out = (int(git(r, "rev-list", "--count", KEEP)) for r in (src, out))
    say("commits before → after (dropped: empty once cut)", f"{n_src} → {n_out} ({n_src - n_out})")
    say("pack MB before (all refs) → after", f"{size(src)} → {size(out)}")

    before = dict(l.split("\t")[::-1] for l in git(src, "ls-tree", "-r", "--format=%(objectname)\t%(path)", KEEP).splitlines())
    after = dict(l.split("\t")[::-1] for l in git(out, "ls-tree", "-r", "--format=%(objectname)\t%(path)", KEEP).splitlines())
    gone = sorted(set(before) - set(after))
    say("tip: files cut", f"{len(gone)}, all on the cut list", all(cut(p) for p in gone))
    say("tip: files added", len(set(after) - set(before)), not set(after) - set(before))
    changed = sorted(p for p in set(before) & set(after) if before[p] != after[p])
    # each changed file's old content matches a rule that applies to it: a [replace] rule, or its path's own
    applies = [(g.partition(" ")[2] or "*", rx) for g, ls in sections.items() if g.startswith("replace") for rx, _ in rules(ls)]
    unexplained = [p for p in changed if not any(n for n in hits(
        src, [before[p]], [rx for g, rx in applies if g == "*" or fnmatch.fnmatch(p, g)]))]
    say("tip: files changed, each by a rule that matched it", f"{len(changed)}: {', '.join(changed) or '-'}"
        + (f"; by none: {', '.join(unexplained)}" if unexplained else ""), not unexplained)

    old, new = blobs(src, KEEP), blobs(out, KEEP)
    say("cut paths in any commit", sum(cut(p) for ps in new.values() for p in ps), not any(cut(p) for ps in new.values() for p in ps))
    cut_blobs = {s for s, ps in old.items() if any(cut(p) for p in ps)}
    say("cut files' contents under any other path", len(cut_blobs & set(new)), not cut_blobs & set(new))
    say("cut blobs in any commit", len(set(CUT_BLOBS) & set(new)), not set(CUT_BLOBS) & set(new))

    # a tip file that names a path the cut took (or a folder that held one), or what NAMES says: code and config break
    # without it; docs (.md) only link to it. A word that only looks like one (deploy/creds, a record's id) isn't
    was_cut = {p for ps in old.values() for p in ps if cut(p)}
    looks = [(c, c[5:].split("*")[0] if c.startswith("glob:") else c, False) for c in CUT]
    looks += [(n, n, True) for n in NAMES]
    names, allowed = {}, []
    for c, p, named in looks:
        r = subprocess.run(["git", "-C", out, "grep", "--no-color", "-n", "-I", "-E", "-e",
                            p if named else "(^|[^A-Za-z0-9_./-])" + p.replace(".", "[.]"), KEEP, "--",
                            ":!scripts/public_history.py"], capture_output=True, text=True, check=False)
        for hit in r.stdout.splitlines():
            path, _, text = hit.partition(":")[2].partition(":")
            words = re.findall(r"(?<![\w./-])" + re.escape(p) + r"[\w./-]*", text)
            if not named and not any(w.rstrip(".") in was_cut or any(g.startswith(w.rstrip("/.") + "/")
                                                                     for g in was_cut) for w in words):
                continue
            why = next((w for (f, n), w in ALLOWED.items() if f == path and n in text.partition(":")[2]), None)
            if why:
                allowed.append(f"{path}  {why}")
            else:
                names.setdefault(c, set()).add(path)
    code = {c: sorted(f for f in fs if not f.endswith(".md")) for c, fs in names.items()}
    say("tip: code and config naming a cut path", sum(map(len, code.values())), not any(code.values()))
    for c, fs in code.items():
        if fs:
            print(f"    {c}: {', '.join(fs)}")
    print(f"--- tip: allowed to name a cut path: {len(set(allowed))}")
    for a in sorted(set(allowed)):
        print(f"    {a}")
    print("--- tip: docs naming a cut path (not a failure): " +
          (", ".join(f"{c} {n}" for c, fs in names.items() if (n := sum(f.endswith(".md") for f in fs))) or "none"))

    if shutil.which("uv"):   # the tip's core tests all import: none needs a cut file
        with tempfile.TemporaryDirectory() as d:
            git(".", "clone", "--quiet", out, f"{d}/tip")
            r = subprocess.run(["nice", "-n", "10", "uv", "run", "--quiet", "--frozen", "pytest", "--collect-only",
                                "-q", "-p", "no:cacheprovider"], cwd=f"{d}/tip", capture_output=True, text=True,
                               check=False,
                               env={**{k: v for k, v in os.environ.items() if k != "VIRTUAL_ENV"},
                                    "MB_TEST_PGDATA": f"{d}/pg"})
        said = r.stdout.strip().splitlines() or [r.stderr.strip() or "no output"]
        say("tip: core pytest collects with no error", said[-1], r.returncode == 0)
        for line in said:
            if line.startswith("ERROR"):
                print(f"    {line}")
    else:
        print("--- uv not on the PATH: the tip's pytest collection not run")

    commits = git(out, "rev-list", KEEP).split()
    kinds = [(g, rx) for g, ls in sections.items() if g.startswith("replace") for rx, _ in rules(ls)]
    left_blobs = hits(out, list(new), [rx for _, rx in kinds])
    left_msgs = hits(out, commits, [rx for _, rx in kinds])
    for i, (g, _) in enumerate(kinds):
        say(f"[{g}] rule {i + 1}: blobs, commits still matching", f"{left_blobs[i]}, {left_msgs[i]}",
            not left_blobs[i] and not left_msgs[i])

    people = git(out, "log", KEEP, "--format=%an <%ae>%n%cn <%ce>%n%(trailers:only,unfold)")
    for i, line in enumerate(sections.get("mailmap", [])):
        for addr in re.findall(r"<([^>]+)>", line)[1:]:
            say(f"[mailmap] line {i + 1}: authors, committers, trailers with its old address",
                people.count(addr), addr not in people)

    if shutil.which("gitleaks"):
        with tempfile.TemporaryDirectory() as d:
            report = f"{d}/gitleaks.json"
            r = subprocess.run(["gitleaks", "git", "--no-banner", "--no-color", "--redact", "--report-format", "json",
                                # -m: merges too (a plain log shows them no diff), each against every parent
                                "--report-path", report, "--log-opts", f"-m {KEEP}", out],
                               capture_output=True, text=True, check=False)
            with open(report) as f:   # by path: gitleaks replaces the file, so an open handle reads it empty
                found = json.load(f)
        scanned = int((re.search(r"(\d+) commits scanned", r.stderr) or [0, 0])[1])
        say("gitleaks commits scanned", scanned, scanned > 0)
        told = int((re.search(r"leaks found: (\d+)", r.stderr) or [0, 0])[1])
        say("gitleaks findings read from its report", f"{len(found)} of {told}", len(found) == told)
        first = {}
        for f in found:   # a hit is listed once, at the first commit gitleaks met it in
            first.setdefault((f["RuleID"], f["File"], f["Match"]), f)
        say("gitleaks findings, distinct (all are listed for a person to read)", f"{len(first)} ({len(found)} in all)")
        for f in first.values():
            print(f"    {f['RuleID']}  {f['File']}:{f['StartLine']}  {f['Commit'][:9]}")
    else:
        print("--- gitleaks not on the PATH: not run")
    return ok


def main():
    if len(sys.argv) != 4:
        sys.exit(__doc__)
    src, values, out = (os.path.abspath(a) for a in sys.argv[1:])
    os.environ["GIT_CONFIG_GLOBAL"] = os.devnull   # a global color.ui=always leaves gitleaks 0 commits to scan
    if os.path.exists(out):
        sys.exit(f"{out} exists: give a new path")
    with tempfile.TemporaryDirectory() as tmp:
        sections = rewrite(src, values, out, tmp)
    sys.exit(0 if check(src, out, sections) else 1)


if __name__ == "__main__":
    main()
