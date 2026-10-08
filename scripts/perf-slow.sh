#!/bin/zsh
# The Mac app's clicks over 100 ms today, each naming what it opened and drew, then its request
# tallies (MB-307): PERF … SLOW, REQS <n>/min, SLOWREQ, CLICKREQ. Only the app in /Applications: agents'
# Debug test hosts are named Pointman too, and draw real threads. `perf-slow.sh 2h` for another span,
# `perf-slow.sh 1d all` for every PERF line, not only the slow ones.
#   PERF thread 812 ms from cache thread 649: 50 of 335 posts (2 image, 1 page) SLOW
span=${1:-1d}
what='eventMessage CONTAINS " SLOW" OR eventMessage BEGINSWITH "REQS" OR eventMessage BEGINSWITH "SLOWREQ" OR eventMessage BEGINSWITH "CLICKREQ"'
[[ $2 == all ]] && what='eventMessage BEGINSWITH "PERF" OR eventMessage BEGINSWITH "REQS"'
/usr/bin/log show --last "$span" --style compact \
  --predicate "subsystem == \"ai.aurelio.messageboard.perf\" AND processImagePath BEGINSWITH \"/Applications/Pointman.app\" AND ($what)" |
  grep -E 'PERF|REQS|SLOWREQ|CLICKREQ' | sed -E 's/^([0-9-]+ [0-9:.]+) .*\] (PERF|REQS|SLOWREQ|CLICKREQ)/\1 \2/'
