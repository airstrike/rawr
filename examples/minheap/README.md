# The min-heap example

The example rawr is built to pass: an interpreter with hot reload and a quick dev loop. A save that reaches code in a dependency the program never used runs that code at once, interpreted, on the dependency's live native values, with state kept. Nothing is compiled, copied or rebuilt on the save path.

## The pieces

- [`heaps`](heaps/src/lib.rs) is a binary min-heap. It stands for any crate from crates.io: the program depends on it and never edits it. Its field `data` and its helpers `position`, `sift_up` and `sift_down` are private.
- [`dijkstra`](dijkstra/src/main.rs) is the program, marked `// rawr`. It runs Dijkstra's algorithm on a 12 × 12 weighted grid, one relaxation per tick, and prints its progress. Stopping it mid-search loses the search.
- [`dijkstra/src/main.rs.save`](dijkstra/src/main.rs.save) is the save: `step` stops leaving stale entries and calls `contains` and `decrease_key` instead. The program never called either before.

Both versions build natively with `cargo build` in `dijkstra/`.

## Running it

```sh
cd examples/minheap/dijkstra
rawr run            # the search starts; let it settle about 30 vertices
cp src/main.rs.save src/main.rs
```

To run it again, restore the original with `git checkout -- src/main.rs`.

## What must happen

1. **First launch.** Cargo builds `heaps` and `std` natively, as published, once. Only the instances the program uses are compiled: `MinHeap<(u64, usize)>`'s `new`, `push`, `pop` and `len`. rawr's driver runs inside that rustc build and records what rustc knows, including each compiled type's layout. rawr interprets `main`, `step` and the rest.
2. **Running.** `Search` is an interpreted value. Its `frontier` holds a native `MinHeap`, with its `Vec` buffer in native memory. `frontier.pop()` is a call from interpreted code into compiled code.
3. **The save.** No native code exists for `contains` or `decrease_key` at `(u64, usize)`. rawr:
   - re-checks only `step`;
   - reads `decrease_key`, `contains`, `position` and `sift_up` from the `heaps` source Cargo already has;
   - enforces privacy itself, as rustc would: these are `heaps`'s own functions, so they may touch `data`;
   - runs them interpreted on the native heap, reaching `self.data` in place through the layout rustc recorded, with no copy of the `Vec`;
   - calls compiled `std` for `self.data.swap(i, parent)` and the like.

   The next tick uses the new `step`. The printed line shows the search going on from where it was: `settled` and `pops` keep counting, and the corner distance agrees with a run that had `main.rs.save` from the start. The reload takes well under 2 s.
4. **Later, optionally.** rawr may compile a native `decrease_key` in the background and switch calls to it. Nothing waits for it.

## What must not happen

- **A copy of `heaps`'s source**, anywhere, under `~/.cargo/rawr` or elsewhere.
- **Generated code written into `heaps`'s modules.**
- **A `[patch]` that points the build at another `heaps`.**
- **Any compile or rebuild of `heaps`** on the save.
- **A refused save, or a restart.** Losing the search's state counts as a failure.

## What the program may not do

Changing `step` to read `s.frontier.data.len()` must give rustc's E0616: `data` is private to `heaps`. The interpreter refuses it exactly as rustc would.

## Why it's hard

- **Layouts come from rustc.** rustc reorders fields and adds padding, so offsets can't be guessed.
- **Native values exist only at compiled instances.** A native value exists only at an instance rustc compiled, so its layout is always on record from that build. A heap of a program type, such as `MinHeap<Task>` with `Task` defined in `dijkstra`, is made by interpreted code, and the interpreter owns its layout.
- **Interpreted crate code is slower** than native until a native form lands. The interpreter bench, `benches/frametime`, measures that.

## Caveat

`heaps` is a path dependency here so the example is self-contained. rawr must treat it as it treats a crates.io dependency, not as program source. If rawr can't yet tell them apart, that is part of what this example has to solve.
