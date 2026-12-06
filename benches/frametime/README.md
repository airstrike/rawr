# frametime

How long one frame of an iced-shaped interface takes, natively and in rawr.

`src/ui` ports iced's layout from iced at be88873: `Length`, `Limits`, `Tree`, `Layout`, `flex::resolve`, and the `Column`, `Row`, `Text` and `Button` widgets. `src/renderer` stands in for iced's renderer and records what a frame draws. `src/main.rs` builds a view of 416 widgets, 7 levels deep.

Each frame builds the view, diffs it with the kept state, lays it out at a new width, sends it a click, draws it and updates the state. The program writes each step's time per frame to the file `FRAMETIME_LOG` names, and prints each step's median, 90th percentile and maximum.

```sh
./run.sh native LOG           # cargo's release build
RAWR_HOME=… ./run.sh interpreted LOG [RAWR]  # every module interpreted
RAWR_HOME=… ./run.sh today LOG [RAWR]        # main.rs interpreted, the rest native in the runner
```

`FRAMES` (100), `SECTIONS` (3), `ROWS` (4) and `COLUMNS` (4) change the run's length and the view's shape.

The interpreter's bar is a layout under 16 ms per frame.
