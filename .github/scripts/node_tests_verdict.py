"""pointman/node-tests from every shard's logs (node-tests.yml): `state` and `description` into $GITHUB_OUTPUT, and
every listed test's outcome by name into the step summary.

The same rule as the release's push checks: the status passes when the only tests that fail are in
node/tests/known_failures.toml, and names their bugs. A shard that didn't finish, or a test file that stopped before
libtest's summary (a crash, a hang past its cap), fails it, since a failure it didn't get to name can't be judged. The
file run `alone` (one process a test) is the exception: its job not finishing, or one of its tests stopping, counts as a
failure named after the file, which the list may know.

    python3 node_tests_verdict.py <the shards' artifacts> <known_failures.toml> <shards> <the file run alone>
"""

import os
import re
import sys
import tomllib
from pathlib import Path

RESULT = re.compile(r"^test (\S+) \.\.\. (ok|FAILED)$", re.M)

root, known_file, shards, alone = Path(sys.argv[1]), sys.argv[2], sys.argv[3].split(), sys.argv[4]
with open(known_file, "rb") as f:
    known = {e["test"]: e["bug"] for e in tomllib.load(f)["known"]}


def is_(name: str, k: str) -> bool:
    return name == k or name.endswith("::" + k)


seen: dict[str, str] = {}               # test: ok or FAILED (FAILED wins over a pass in another file of the same name)
missing, stopped = [], []
for shard in [*shards, "alone"]:
    files = root / f"node-test-logs-{shard}" / "files.tsv"
    if not files.exists():              # its runner stopped answering, or the build failed
        if shard == "alone":
            seen[alone] = "FAILED"
        else:
            missing.append(shard)
        continue
    if shard == "alone":                # each of its tests run on its own: it counts as passed unless one stopped
        seen[alone] = "ok"
    for line in files.read_text().splitlines():
        name, rc = line.split("\t")[:2]
        text = (files.parent / f"{name}.log").read_text(errors="replace")
        for test, how in RESULT.findall(text):
            if seen.get(test) != "FAILED":
                seen[test] = how
        if rc != "0" and not re.search(r"^test result: ", text, re.M):
            if shard == "alone":
                seen[alone] = "FAILED"
            else:
                stopped.append(name)

here = {k: next((h for t, h in seen.items() if is_(t, k) and h == "FAILED"),
                next((h for t, h in seen.items() if is_(t, k)), "not run")) for k in known}
failed = sorted(t for t, how in seen.items() if how == "FAILED")
new = [t for t in failed if not any(is_(t, k) for k in known)]
bugs = sorted({known[k] for k, h in here.items() if h == "FAILED"})
passed = [k for k, h in here.items() if h == "ok"]

if missing:
    state, said = "failure", f"node tests: shard {', '.join(missing)} didn't finish"
elif stopped:
    state, said = "failure", f"node tests failed: {', '.join(stopped[:3])} stopped before its test result (a crash?)"
elif new:
    state, said = "failure", f"{len(failed)} node tests failed, {len(new)} not known: {', '.join(new[:3])}"
else:
    state, said = "success", "node tests passed"
    if bugs:
        said += f", {len(failed)} known failing ({', '.join(bugs)})"
    if passed:
        said += f"; {len(passed)} listed passed ({', '.join(sorted({known[k] for k in passed}))})"

with open(os.environ["GITHUB_OUTPUT"], "a") as out:
    out.write(f"state={state}\ndescription={said[:140]}\n")
rows = [f"| `{k}` | {b} | {here[k]} |" for k, b in known.items()]
with open(os.environ.get("GITHUB_STEP_SUMMARY", os.devnull), "a") as out:
    out.write(f"### {state}: {said}\n\n" + "".join(f"- not known, failed: `{t}`\n" for t in new)
              + "\n| listed test | bug | here |\n|---|---|---|\n" + "\n".join(rows) + "\n")
print(state, said)
