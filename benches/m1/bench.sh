#!/bin/sh
# The closing bench: never-seen edits on fresh copies, button first, then the
# repeat edits #2722 measured, container first. Nothing else may be running.
cd . || exit 1
run() { echo "== $1"; shift; python3 target/tmp/m1/m1.py target/release/rawr "$@" 2>&1 | grep -E "^launch|swapped|restarted|failed|no event|timeout|no output" | cut -c1-40; }
date; uptime; ps -axo command | grep -cE "^[^ ]*/(cargo|rustc) "
run "never seen: button" target/tmp/m1/runs/final-new-row row target/tmp/m1/new-rowcontrol
run "never seen: container, padding, row, nested" target/tmp/m1/runs/final-new-m1 m1 target/tmp/m1/new-tinted
run "repeat: container, padding, row, nested" target/tmp/m1/runs/final-m1 m1
run "repeat: button" target/tmp/m1/runs/final-row row
grep -hE "^count [0-9]" target/tmp/m1/runs/final-new-row/mcp.log target/tmp/m1/runs/final-row/mcp.log
date; uptime
