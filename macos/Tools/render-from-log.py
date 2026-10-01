#!/usr/bin/env python3
"""Rebuild a render that a test printed with logPNG (MacAppTests.swift) from an xcodebuild log.

    python3 macos/Tools/render-from-log.py /tmp/test.log machines out.png
"""
import base64
import re
import sys
from collections import Counter, defaultdict

log, name, out = sys.argv[1:4]
copies: dict[int, Counter] = defaultdict(Counter)
for m in re.finditer(rf"render-chunk {re.escape(name)} (\d+) ([A-Za-z0-9+/=]+)", open(log, errors="replace").read()):
    copies[int(m.group(1))][m.group(2)] += 1
if not copies or sorted(copies) != list(range(len(copies))):
    sys.exit(f"missing chunks for {name}")
# each chunk is printed three times: the copy that agrees with another is the intact one
best = [copies[n].most_common(1)[0][0] for n in range(len(copies))]
open(out, "wb").write(base64.b64decode("".join(best)))
print(out)
