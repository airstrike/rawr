#!/usr/bin/env node
// The workspace packages a set of changed files can affect, as the package
// selection the pre-commit hook lints (D1168):
//
//   git diff --cached --name-only | node scripts/affected.mjs [+toolchain]
//
// prints Cargo's selection one argument pair per line (`-p <package>`, or
// `--workspace` when that is everything), and nothing when no file can
// affect a build. pre-push still lints the whole workspace.
//
// A file belongs to the package whose directory is its longest prefix, and
// counts only when Cargo compiles from it: it lies under the directory of one
// of the package's targets (`src/`, `tests/`, `benches/`, `examples/`, or the
// target file itself, like `build.rs`), or it is a file at the top of the
// package's directory other than Markdown, a licence, a dotfile or
// rustfmt.toml (the manifest, and inputs a build script or an `include_str!`
// reads, like `build.template`). So `plan/`, `site/`, `.agents/` and docs
// under the root package's directory count for nothing. A file every package
// builds with (Cargo.lock, Clippy's or Cargo's configuration, the toolchain
// file) selects the whole workspace.
//
// The selection is the packages that own a changed file, every workspace
// package that depends on one of those (by any kind of dependency, since a
// dev-dependency's tests link it too), transitively, and the keepers below.
//
// Keepers. Under resolver 3 a selection unifies features only across the
// packages it selects, so a narrower one builds shared dependencies with
// fewer features than `--workspace` does (smallvec without `const_generics`,
// syn without `visit-mut`), and every unit above them gets a new hash. On
// 2026-12-05, after a warm `--workspace` Clippy, the selection for a change
// to `src/` alone (rawr and its ten dependents) recompiled 66 of its 299
// units in 57 s with no code changed. The keepers are the packages whose
// absence from `--workspace` changes some unit's features (then rawr,
// rawr_codegen, rawr-import, rawr-lock-bench, rawr-import-cli, invaders and
// rawr-gui). Any selection that includes them builds every unit with the
// features `--workspace` gives it, so the hook, pre-push and any other
// selection share one set of units. They are found from Cargo's unit graph
// and kept in `<target>/.rawr-builds/keepers.json` until a manifest, the
// lockfile or the toolchain changes. When they can't be found, or don't
// keep the features, the selection is `--workspace`.

import { spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import { dirname, join, relative, sep } from "node:path";

const WHOLE = new Set(["Cargo.lock", "clippy.toml", ".clippy.toml", ".cargo/config.toml", ".cargo/config", "rust-toolchain", "rust-toolchain.toml"]);
const IGNORED = /^(?:.*\.md|LICENSE.*|\..*|rustfmt\.toml)$/;
// The hook's Clippy arguments, which the unit graph must match.
const TARGETS = ["--all-targets"];

const toolchain = process.argv[2]?.startsWith("+") ? [process.argv[2]] : [];

function metadata() {
  const found = spawnSync("cargo", [...toolchain, "metadata", "--no-deps", "--format-version", "1"], {
    encoding: "utf8",
    stdio: ["ignore", "pipe", "inherit"],
    maxBuffer: 1 << 28,
  });
  if (found.status !== 0) process.exit(found.status ?? 1);
  return JSON.parse(found.stdout);
}

// The workspace's packages, each with its directory relative to the root,
// the top-level entries its targets compile from, and the workspace
// packages it depends on.
function packages(found) {
  const members = new Set(found.workspace_members);
  const listed = found.packages.filter((each) => members.has(each.id));
  const named = new Map(listed.map((each) => [dirname(each.manifest_path), each.name]));
  return listed.map((each) => {
    const directory = dirname(each.manifest_path);
    return {
      name: each.name,
      manifest: each.manifest_path,
      directory: relative(found.workspace_root, directory).split(sep).join("/"),
      sources: new Set(each.targets.map((target) => relative(directory, target.src_path).split(sep)[0])),
      dependencies: each.dependencies.map((dependency) => named.get(dependency.path)).filter(Boolean),
    };
  });
}

// The package `file` counts for, or none.
function owner(file, all) {
  const inside = (each) => each.directory === "" || file.startsWith(`${each.directory}/`);
  const found = all.filter(inside).sort((a, b) => b.directory.length - a.directory.length)[0];
  if (!found) return null;
  const path = found.directory === "" ? file : file.slice(found.directory.length + 1);
  const [first, ...rest] = path.split("/");
  if (found.sources.has(first)) return found.name;
  return rest.length === 0 && !IGNORED.test(first) ? found.name : null;
}

// The names of the packages owning `files`, with their dependents.
function affected(files, all) {
  const selected = new Set(files.map((file) => owner(file, all)).filter(Boolean));
  for (let grew = true; grew; ) {
    grew = false;
    for (const each of all) {
      if (selected.has(each.name) || !each.dependencies.some((name) => selected.has(name))) continue;
      selected.add(each.name);
      grew = true;
    }
  }
  return selected;
}

// The units Clippy would build for `selection`, each as one string that
// differs when its features do, or null when Cargo can't say.
function units(selection) {
  return new Promise((done) => {
    const args = [...toolchain, "clippy", ...selection, ...TARGETS, "--unit-graph", "-Z", "unstable-options"];
    const cargo = spawn("cargo", args, { stdio: ["ignore", "pipe", "ignore"] });
    let text = "";
    cargo.stdout.setEncoding("utf8").on("data", (part) => (text += part));
    cargo.on("close", (status) => {
      if (status !== 0) return done(null);
      const graph = JSON.parse(text).units;
      done(graph.map((unit) => [unit.pkg_id, unit.target.name, unit.target.kind, unit.mode, unit.platform, unit.profile.name, unit.features].join("|")));
    });
  });
}

// `work` over `items`, eight at a time.
async function pooled(items, work) {
  const results = [];
  let next = 0;
  const worker = async () => {
    while (next < items.length) {
      const at = next++;
      results[at] = await work(items[at]);
    }
  };
  await Promise.all(Array.from({ length: 8 }, worker));
  return results;
}

// The keepers, or null when no selection short of the workspace keeps its
// features.
async function keepers(all) {
  const whole = await units(["--workspace"]);
  if (!whole) return null;
  const known = new Set(whole);
  const kept = (graph) => graph !== null && graph.every((unit) => known.has(unit));
  const names = all.map((each) => each.name);
  const without = await pooled(names, (name) => units(["--workspace", "--exclude", name]));
  const found = names.filter((_, at) => !kept(without[at]));
  // Features only grow as packages join a selection, so the keepers hold
  // for any selection when they hold with each other package added alone.
  const select = (extra) => [...found, ...extra].flatMap((name) => ["-p", name]);
  const others = names.filter((name) => !found.includes(name));
  const checked = await pooled([[], ...others.map((name) => [name])], (extra) => units(select(extra)));
  return checked.every(kept) ? found : null;
}

async function main() {
  const files = fs.readFileSync(0, "utf8").split("\n").filter(Boolean);
  const found = metadata();
  const all = packages(found);
  const selected = files.some((file) => WHOLE.has(file)) ? new Set(all.map((each) => each.name)) : affected(files, all);
  if (selected.size === 0) return;

  const hash = createHash("sha256");
  hash.update(toolchain.join(" "));
  hash.update(spawnSync("rustc", [...toolchain, "-vV"], { encoding: "utf8" }).stdout ?? "");
  for (const path of [join(found.workspace_root, "Cargo.lock"), ...all.map((each) => each.manifest)]) {
    hash.update(path);
    hash.update(fs.readFileSync(path));
  }
  const key = hash.digest("hex");
  const cache = join(found.target_directory, ".rawr-builds", "keepers.json");
  let saved = null;
  try {
    saved = JSON.parse(fs.readFileSync(cache, "utf8"));
  } catch {}
  if (saved?.key !== key) {
    console.error("Finding the packages that keep the workspace's features...");
    saved = { key, keepers: await keepers(all) };
    fs.mkdirSync(dirname(cache), { recursive: true });
    fs.writeFileSync(cache, JSON.stringify(saved));
  }

  if (saved.keepers === null) return void console.log("--workspace");
  saved.keepers.forEach((name) => selected.add(name));
  if (selected.size === all.length) return void console.log("--workspace");
  for (const each of all) if (selected.has(each.name)) console.log(`-p ${each.name}`);
}

await main();
