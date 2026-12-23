#!/bin/sh
# First use of combo_box and of scrollable in prepared projects, then a
# relaunch followed by a save. Nothing else may be running.
cd . || exit 1
run() { echo "== $1"; shift; python3 target/tmp/m1/m1.py target/release/rawr "$@" 2>&1 | grep -E "^launch|^first launch|swapped|restarted|failed|no event|timeout|no output" | cut -c1-60; }
date; uptime; ps -axo command | grep -cE "^[^ ]*/(cargo|rustc) "
run "first use: scrollable" target/tmp/m1/runs/fu-scroll scroll target/tmp/m1/new-scroll
run "first use: combo_box" target/tmp/m1/runs/fu-combo combo target/tmp/m1/new-combo
run "relaunch, then saves" target/tmp/m1/runs/fu-relaunch m1 target/tmp/m1/tinted relaunch
date; uptime
