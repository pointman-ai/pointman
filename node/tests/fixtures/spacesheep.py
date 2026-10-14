#!/usr/bin/env python3
# The Spacesheep CLI, stood in for (node/src/docs_publish.rs's tests, node/tests/docs.rs): each call's
# arguments kept in calls.jsonl beside it, and deploy answering as the real one does with --json (a new
# space at its slug; an update keeps its space's URL, from spaces.json beside it). `signed_out` beside it:
# exit 3, as the CLI does with no key; `refuse`: a deploy refused.
import json, os, sys
here = os.path.dirname(os.path.abspath(__file__))
args = sys.argv[1:]
with open(os.path.join(here, "calls.jsonl"), "a") as f:
    f.write(json.dumps({"args": args, "quiet": os.environ.get("SPACESHEEP_QUIET")}) + "\n")
if os.path.exists(os.path.join(here, "signed_out")):
    sys.stderr.write("\n  ✗ not signed in — run `spacesheep login` (or set SPACESHEEP_KEY)\n\n")
    sys.exit(3)
if os.path.exists(os.path.join(here, "refuse")):
    sys.stderr.write("\n  ✗ deploy refused — rate_limited: too many deploys today\n\n")
    sys.exit(1)
o = {}
i = 2
while i < len(args):
    if args[i] in ("--new", "--no-manifest", "--json"):
        i += 1
    else:
        o[args[i]] = args[i + 1]
        i += 2
assert args[0] == "deploy" and os.path.isfile(args[1]) and args[1].endswith(".html"), args
spaces_file = os.path.join(here, "spaces.json")
spaces = json.load(open(spaces_file)) if os.path.exists(spaces_file) else {}
if "--space" in o:
    uuid = o["--space"]
    url = spaces.get(uuid) or "https://spacesheep.dev/@james/" + uuid
else:
    uuid, url = "u-" + o["--slug"], "https://spacesheep.dev/@james/" + o["--slug"]
    spaces[uuid] = url
    json.dump(spaces, open(spaces_file, "w"))
print(json.dumps({"uuid": uuid, "url": url, "is_update": "--space" in o, "sha": "abc"}, indent=2))
