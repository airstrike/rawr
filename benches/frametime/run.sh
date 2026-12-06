#!/bin/sh
# Frame time of iced's widget code, ported in src/ui, three ways:
#   native       cargo's release build: every module native and optimized
#   today        rawr: main.rs interpreted, the ui and renderer modules
#                native in the runner (its dev profile), as M1 runs iced
#                today
#   interpreted  rawr: every module interpreted, the widgets included
# Each frame's view, diff, layout, update and draw times go to LOG, one line
# per frame; stdout gets their median, 90th percentile and maximum.
#
# Usage: run.sh MODE LOG [RAWR]
#   RAWR is the rawr binary, `rawr` on PATH by default. rawr's modes need
#   RAWR_HOME. FRAMES (100), SECTIONS (3), ROWS (4) and COLUMNS (4) pass
#   through to the program.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
mode=${1:?usage: run.sh native|today|interpreted LOG [RAWR]}
log=${2:?usage: run.sh native|today|interpreted LOG [RAWR]}
rawr=${3:-rawr}
unset CARGO_TARGET_DIR RUSTFLAGS RAWR_VERBOSE RAWR_RUNTIME_OPT_LEVEL
FRAMETIME_LOG=$log
export FRAMETIME_LOG
case $mode in
native)
    cd "$here"
    exec cargo run --release --quiet
    ;;
interpreted)
    cd "$here"
    exec "$rawr" run .
    ;;
today)
    # A copy whose modules other than main.rs have no marker, so rawr
    # builds them native into the runner.
    copy=$here/target/today
    rm -rf "$copy/src"
    mkdir -p "$copy"
    cp "$here/Cargo.toml" "$copy/"
    cp -R "$here/src" "$copy/src"
    find "$copy/src" -name '*.rs' ! -path "$copy/src/main.rs" | while read -r module; do
        sed -i.marked '1{/^\/\/ rawr$/d;}' "$module"
        rm "$module.marked"
    done
    cd "$copy"
    exec "$rawr" run .
    ;;
*)
    echo "usage: run.sh native|today|interpreted LOG [RAWR]" >&2
    exit 2
    ;;
esac
