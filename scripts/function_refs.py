"""Which module-level functions nothing references, proved by resolving references rather than
grepping names (the nightly dead-code pass, MB-772/MB-848: a name-grep leaves ~300 candidates that
are all decorator-registered routes or same-file callers).

Every `def`/`async def` at a module's top level in hand-written Python (generated *_pb2* files and
src/pointman, src/buf are skipped) lands in one bucket:

  reached       a decorator sits on it (route/registry registration), it is in its module's
                `__all__`, a pyproject entry point names it, its file is force-included into a
                wheel (the SDK's shipped modules: outside-tree callers may import them), or a
                non-test module reaches it through the import graph (`from m import f`,
                `from m import *`, `pkg.mod.f` attribute chains, same-file use from outside its
                own body)
  test-only     only tests reference it (tests/**, conftest, test_*, fake_*)
  string/attr   no resolved reference, but its name appears in a string literal or as an attribute
                on a base the graph cannot resolve (getattr-style lookups): proves nothing
  unreferenced none of the above — the candidates, each still verified by hand before removal

What this cannot see, so it can never prove those reached: reflection with computed strings,
importlib, and callers from outside the Python tree (Rust, Swift, TypeScript). Usage:

    uv run python scripts/function_refs.py               # summary + the unreferenced table
    uv run python scripts/function_refs.py --list test-only
    uv run python scripts/function_refs.py --why add_note
    uv run python scripts/function_refs.py --json
"""

from __future__ import annotations

import argparse
import ast
import json
import sys
import tomllib
from collections import defaultdict
from dataclasses import dataclass, field
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent

SKIP_DIRS = {
    ".git",
    ".venv",
    "__pycache__",
    "node_modules",
    ".pytest_cache",
    ".ruff_cache",
}
GENERATED_UNDER_SRC = {"pointman", "buf"}  # generated from proto/ (proto/tools/gen.sh)
TEST_STEMS = ("test_", "fake_", "conftest")


def is_generated(path: Path) -> bool:
    parts = path.parts
    if any("_pb2" in part for part in parts):
        return True
    return len(parts) > 2 and parts[-3] == "src" and parts[-2] in GENERATED_UNDER_SRC


def is_test(path: Path) -> bool:
    return "tests" in path.parts or path.stem.startswith(TEST_STEMS)


def module_name(path: Path, root: Path) -> str:
    """The dotted module name of a file: dotted from above its topmost package
    (src/messageboard/server/app.py → messageboard.server.app; scripts/load_stream.py →
    load_stream, as scripts/ is not a package)."""
    parts = path.resolve().relative_to(root).with_suffix("").parts
    depth = 0
    while (
        depth < len(parts) - 1
        and root.joinpath(*parts[: len(parts) - 1 - depth], "__init__.py").exists()
    ):
        depth += 1
    return ".".join(parts[len(parts) - 1 - depth :])


@dataclass
class Def:
    module: str
    name: str
    file: Path
    line: int
    decorators: int = 0
    in_all: bool = False
    entry_point: bool = False
    shipped: bool = False  # its file is force-included into a wheel: outside-tree callers may use it
    refs: list[tuple[Path, str]] = field(default_factory=list)  # from non-test files
    test_refs: list[tuple[Path, str]] = field(default_factory=list)
    node: ast.AST | None = (
        None  # its FunctionDef: same-file scopes are keyed by node, not name
    )

    @property
    def all_refs(self) -> list[tuple[Path, str]]:
        return self.refs + self.test_refs

    def self_only(self) -> bool:
        """No reference from another file and none from its own file's other scopes."""
        return not self.all_refs

    def where(self) -> str:
        return f"{self.file}:{self.line}"


@dataclass
class File:
    path: Path
    module: str
    is_test: bool
    defs: dict[str, Def] = field(default_factory=dict)
    binds: dict[str, set[str]] = field(
        default_factory=dict
    )  # local name → dotted module candidates
    imported: set[str] = field(
        default_factory=set
    )  # names taken by `from x import name`
    name_uses: dict[str, set[object]] = field(
        default_factory=dict
    )  # name → enclosing scopes: "<module>" or the def's own AST node
    strings: set[str] = field(default_factory=set)
    weak_attrs: set[str] = field(
        default_factory=set
    )  # attrs read on bases the graph can't resolve
    module_attrs: list[tuple[str, str]] = field(
        default_factory=list
    )  # (dotted module, attr chain)


def collect_file(path: Path, module: str, is_test: bool) -> File:
    f = File(path, module, is_test)
    tree = ast.parse(path.read_text(encoding="utf-8"), filename=str(path))

    def bind(local: str, target: str) -> None:
        f.binds.setdefault(local, set()).add(target)

    def walk(node: ast.AST, scope: object, module_level: bool) -> None:
        for child in ast.iter_child_nodes(node):
            if isinstance(child, (ast.FunctionDef, ast.AsyncFunctionDef)):
                if module_level:
                    f.defs[child.name] = Def(
                        module,
                        child.name,
                        path,
                        child.lineno,
                        decorators=len(child.decorator_list),
                        node=child,
                    )
                # the scope of everything inside is this def's node, not its name: a same-named
                # method or nested def is a different node, so its uses still count as references
                walk(child, child, module_level=False)
            elif isinstance(child, ast.ClassDef):
                walk(child, scope, module_level=False)
            elif isinstance(child, ast.Import):
                for a in child.names:
                    bind(a.asname or a.name.split(".")[0], a.name)
            elif isinstance(child, ast.ImportFrom):
                # `from .x import y` resolves against this module's package, level dots and all
                parts = module.split(".")
                base = parts[: len(parts) - child.level] if child.level else []
                target = (
                    ".".join([*base, child.module]) if child.module else ".".join(base)
                )
                for a in child.names:
                    if a.name == "*":
                        bind("<star>", target)
                    else:
                        local = a.asname or a.name
                        f.imported.add(local)
                        bind(local, target)  # y may be a def in the target module…
                        bind(
                            local, f"{target}.{a.name}"
                        )  # …or a submodule of it, for attr chains
            elif isinstance(child, ast.Attribute):
                segs, base = [], child
                while isinstance(base, ast.Attribute):
                    segs.append(base.attr)
                    base = base.value
                if isinstance(base, ast.Name) and base.id in f.binds:
                    for target in f.binds[base.id]:
                        f.module_attrs.append((target, ".".join(reversed(segs))))
                else:
                    f.weak_attrs.add(child.attr)
                walk(
                    base, scope, module_level
                )  # uses inside the base expression still count
            elif isinstance(child, ast.Name) and isinstance(child.ctx, ast.Load):
                f.name_uses.setdefault(child.id, set()).add(scope)
            elif isinstance(child, ast.Constant) and isinstance(child.value, str):
                f.strings.add(child.value)
                walk(child, scope, module_level)
            else:
                walk(child, scope, module_level)

    walk(tree, "<module>", module_level=True)

    # `__all__` (assigned or augmented at module level): literal string elements
    all_names: set[str] = set()
    for node in tree.body:
        value = None
        if (
            isinstance(node, ast.Assign)
            and any(isinstance(t, ast.Name) and t.id == "__all__" for t in node.targets)
            or isinstance(node, ast.AugAssign)
            and isinstance(node.target, ast.Name)
            and node.target.id == "__all__"
        ):
            value = node.value
        if isinstance(value, (ast.List, ast.Set, ast.Tuple)):
            all_names |= {
                e.value
                for e in value.elts
                if isinstance(e, ast.Constant) and isinstance(e.value, str)
            }
    for name in all_names & f.defs.keys():
        f.defs[name].in_all = True
    return f


def analyze(root: Path) -> Report:
    root = root.resolve()  # `--root .` or a symlink (/tmp on macOS) must name the same tree the files resolve to
    files: list[File] = []
    for path in sorted(root.rglob("*.py")):
        if any(part in SKIP_DIRS for part in path.parts) or is_generated(path):
            continue
        try:
            file = collect_file(path, module_name(path, root), is_test(path))
        except (SyntaxError, UnicodeDecodeError):
            continue  # unparseable: leave it out of the graph rather than guess
        files.append(file)
    if not files:
        raise ValueError(
            f"no hand-written Python files under {root}: is --root pointing at the tree?"
        )
    by_name: dict[str, list[File]] = defaultdict(list)
    for file in files:
        by_name[file.module].append(file)

    # pyproject entry points ([project.scripts], [project.entry-points.*]): "module:func"; and the
    # files a wheel force-includes (the SDK's shipped modules: extension repos outside this tree
    # import them, so their defs can never be proven dead from inside it)
    entry_points: set[tuple[str, str]] = set()
    shipped: set[Path] = set()
    for pp in root.rglob("pyproject.toml"):
        if any(part in SKIP_DIRS for part in pp.parts):
            continue
        try:
            data = tomllib.loads(pp.read_text(encoding="utf-8"))
        except (tomllib.TOMLDecodeError, UnicodeDecodeError):
            continue
        groups = [data.get("project", {}).get("scripts", {})]
        groups += [
            g
            for g in data.get("project", {}).get("entry-points", {}).values()
            if isinstance(g, dict)
        ]
        for group in groups:
            for target in (group or {}).values():
                if isinstance(target, str) and ":" in target:
                    mod, func = target.split(":", 1)
                    entry_points.add(
                        (mod.strip(), func.strip().split("(")[0].split(".")[0])
                    )
        force = (
            data.get("tool", {})
            .get("hatch", {})
            .get("build", {})
            .get("targets", {})
            .get("wheel", {})
            .get("force-include", {})
        )
        for src in force if isinstance(force, dict) else ():
            if str(src).endswith(".py"):
                shipped.add((pp.parent / src).resolve())

    strings: dict[str, int] = defaultdict(int)
    weak_attrs: dict[str, int] = defaultdict(int)
    for file in files:
        for s in file.strings:
            strings[s] += 1
        for a in file.weak_attrs:
            weak_attrs[a] += 1

    defs = [d for file in files if not file.is_test for d in file.defs.values()]

    def add_ref(d: Def, src: File, kind: str) -> None:
        (d.test_refs if src.is_test else d.refs).append((src.path, kind))

    for src in files:
        # which defs each name in this file can mean: its own module's, plus every module it
        # from-imports that name from (directly or by star)
        visible: dict[str, list[Def]] = defaultdict(list)
        for f in by_name.get(src.module, []):
            for name, d in f.defs.items():
                visible[name].append(d)
        for local, targets in src.binds.items():
            if local == "<star>":
                for target in targets:
                    for f in by_name.get(target, []):
                        for name, d in f.defs.items():
                            if not name.startswith("_"):
                                visible[name].append(d)
            else:
                for target in targets:
                    for f in by_name.get(target, []):
                        if local in f.defs:
                            visible[local].append(f.defs[local])
        for name in src.imported:
            for d in visible.get(name, []):
                if src.path != d.file:
                    add_ref(
                        d, src, "import"
                    )  # importing a name references it (use or re-export)
        for name, scopes in src.name_uses.items():
            for d in visible.get(name, []):
                if src.path == d.file:
                    if scopes - {
                        d.node
                    }:  # used outside its own body: another def's node, or module level
                        add_ref(d, src, "same-file")
                else:
                    add_ref(d, src, "use")
        for start, segs in src.module_attrs:
            cur = start
            hops = segs.split(".")
            for hop in hops[:-1]:
                nxt = f"{cur}.{hop}"
                if nxt not in by_name:
                    cur = None
                    break
                cur = nxt
            if cur is None:
                continue
            for f in by_name.get(cur, []):
                d = f.defs.get(hops[-1])
                if d is not None:
                    add_ref(d, src, "attr")

    for d in defs:
        for mod, func in entry_points:
            # the SDK's pyproject names its force-included modules at the top level, so a suffix
            # match covers files analyzed under src/messageboard/extensions/sdk
            if d.name == func and (mod == d.module or d.module.endswith("." + mod)):
                d.entry_point = True
        if d.file.resolve() in shipped:
            d.shipped = True

    return Report(
        files=len(files), defs=defs, strings=dict(strings), weak_attrs=dict(weak_attrs)
    )


@dataclass
class Report:
    files: int
    defs: list[Def]
    strings: dict[str, int]
    weak_attrs: dict[str, int]

    def bucket(self, d: Def) -> str:
        if d.decorators or d.in_all or d.entry_point or d.shipped or d.refs:
            return "reached"
        if d.test_refs:
            return "test-only"
        if d.name in self.strings or d.name in self.weak_attrs:
            return "string/attr"
        return "unreferenced"

    def of(self, bucket: str) -> list[Def]:
        return sorted(
            (d for d in self.defs if self.bucket(d) == bucket),
            key=lambda d: (d.module, d.name),
        )

    def counts(self) -> dict[str, int]:
        counts: dict[str, int] = defaultdict(int)
        for d in self.defs:
            counts[self.bucket(d)] += 1
        return dict(counts)


def note(report: Report, d: Def) -> str:
    bits = []
    if d.shipped:
        bits.append("file shipped in a wheel (force-include)")
    if d.self_only():
        bits.append("self-contained: no reference anywhere")
    if report.weak_attrs.get(d.name):
        bits.append(f"attr on unresolvable base ×{report.weak_attrs[d.name]}")
    if report.strings.get(d.name):
        bits.append(f"in string literals ×{report.strings[d.name]}")
    return ", ".join(bits) or "no trace at all"


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(
        description="Prove module-level functions unreferenced, without a name-grep."
    )
    ap.add_argument(
        "--root",
        type=Path,
        default=REPO,
        help="the tree to analyze (default: this repo)",
    )
    ap.add_argument(
        "--list",
        choices=["reached", "test-only", "string/attr", "unreferenced"],
        default="unreferenced",
        help="which bucket to list (default: unreferenced)",
    )
    ap.add_argument("--why", metavar="NAME", help="the evidence for one function name")
    ap.add_argument(
        "--json",
        action="store_true",
        help="machine-readable, every def with its evidence",
    )
    args = ap.parse_args(argv)

    try:
        report = analyze(args.root)
    except ValueError as e:
        print(f"error: {e}", file=sys.stderr)
        return 2

    if args.json:
        json.dump(
            {
                "files": report.files,
                "counts": report.counts(),
                "defs": [
                    {
                        "module": d.module,
                        "name": d.name,
                        "line": d.line,
                        "bucket": report.bucket(d),
                        "note": note(report, d),
                        "refs": sorted(
                            {
                                (str(p.relative_to(args.root.resolve())), k)
                                for p, k in d.all_refs
                            }
                        ),
                    }
                    for d in report.defs
                ],
            },
            sys.stdout,
            indent=1,
        )
        print()
        return 0

    if args.why:
        found = [d for d in report.defs if d.name == args.why]
        if not found:
            print(f"no module-level def named {args.why!r} outside tests")
            return 1
        for d in found:
            print(f"{d.module}.{d.name}  ({d.where()})  → {report.bucket(d)}")
            if d.decorators:
                print(f"  decorator ×{d.decorators}")
            if d.in_all:
                print("  in __all__")
            if d.entry_point:
                print("  pyproject entry point")
            if d.shipped:
                print("  file shipped in a wheel (force-include)")
            for p, kind in sorted(set(d.all_refs)):
                print(f"  {kind:<9} {p}")
            if (
                not d.all_refs
                and not d.decorators
                and not d.in_all
                and not d.entry_point
            ):
                print(f"  {note(report, d)}")
        return 0

    counts = report.counts()
    print(
        f"{len(report.defs)} module-level functions in {report.files} hand-written files"
    )
    for b in ("reached", "test-only", "string/attr", "unreferenced"):
        print(f"  {b:<14} {counts.get(b, 0):>5}")
    rows = report.of(args.list)
    print(f"\n{args.list} ({len(rows)}):")
    for d in rows:
        print(f"  {d.module:<52} {d.name:<32} {d.line:>5}  {note(report, d)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
