M1 save bench
=============

The M1 bench times a save in a running iced app through `rawr mcp`. It runs
from the first byte written to the file until the window shows the edit. It
was the yardstick for the 0.5 work on first-use saves (#2698).

The harness is a set of scripts kept as they were run. It is not yet a proper
bench: it has no JSON output, no fixed sample count and no comparison step.

Files
-----

- `m1.py` drives one run: `m1.py RAWR_BIN OUT_DIR m1|scroll|combo|row [PROJECT] [prepare|relaunch]`.
  It launches the project, saves each edit, waits for rawr's `swapped`,
  `restarted` or `failed` event, clicks the counter and screenshots the window.
  It prints one `<save> swapped <seconds>s` line per save.
  - `prepare` launches the base and stops.
  - `relaunch` launches and stops once first, so the timed save follows a relaunch.
- `steps.py` reads an `mcp.log` and prints each save's slowest steps, from rawr's verbose step timings.
- `bench.sh` runs the repeat saves and the never-seen button save.
- `bench-first-use.sh` runs the first use of `scrollable`, the first use of
  `combo_box`, and a save right after a relaunch.
- `m1-base.rs` is the app before any save. Each save writes one edit file over
  `src/main.rs`:
  - `m1-edit1.rs` wraps the view in a container;
  - `m1-edit2.rs` changes its padding;
  - `row-edit1.rs` adds a row with a button;
  - `nest-edit1.rs` nests containers;
  - `scroll-edit1.rs` adds a `scrollable`;
  - `combo-edit1.rs` adds a `combo_box`.
- `projects/` holds the bench apps' sources. `tinted` and the `new-*` copies
  use iced at `be88873d`.
- `runs/` holds the printed output of past runs:
  - `release-282db36da.txt` is the release-build run behind the 0.5.26 numbers below;
  - `terminal-history.txt` holds runs that printed only to a terminal, by date;
  - the other files are the output of single runs, named by what they timed.

The scripts expect the projects under `target/tmp/m1/` and rawr's cache at
`target/tmp/rawr-home`. They run from the repository root.

Most runs used the `local` profile. Only a release build's numbers count for a
release (see `release-282db36da.txt`). Load averages are printed with each
run, and the machine was shared during most of them.

Results
-------

The release build at 28749c627 (0.5.26), on an Apple M2 Max, 2026-12-23:

| Save | Time | Kept state |
|---|---|---|
| First use of `scrollable` | 1.27 s | the counter went 1 → 2 after the save |
| First use of `combo_box` | 1.92 s | rawr printed "state kept"; the counter went 1 → 2 |
| First save after a relaunch | 0.66 s | the counter went 1 → 2 |
| The next three saves | 0.48, 0.44 and 0.53 s | |

On 2026-12-05 the same saves took 21–25 s for the first edit and 2–7 s for
the others (`terminal-history.txt`).
