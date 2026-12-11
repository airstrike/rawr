#!/usr/bin/env node
// Cargo, followed by a prune of what no current build in its profile
// directory names (#1732, after #1731's install prune):
//
//   scripts/cargo.mjs [+toolchain] <subcommand> <arguments>
//
// For `build`, `check`, `clippy`, `test`, `bench`, `run` and `doc` the build's
// JSON messages are read from Cargo's stdout (everything else on it, a test's
// or a program's output, passes through) and recorded as the build's key:
// its arguments before `--`, the directory it ran in, its toolchain and its
// flags. `nextest <command>` (cargo-nextest's `run`, `list` or `archive`)
// is recorded as well, through its `--cargo-message-format`, since its own
// `--message-format` is the tests' output. A `--message-format` of `human`
// or `short` becomes Cargo's JSON with
// diagnostics rendered that way on stderr; a JSON one passes its messages
// through as well. A run of a key replaces the key's record. A build that did
// not finish adds what it reached to the record instead, so a compile error
// costs no rebuild. Any other subcommand is plain Cargo.
//
// Records live in `<target>/.rawr-builds/<profile>`. Each carries two
// generations: the workspace's, Cargo.lock as it is (every version bump
// moves it), and the dependencies', the lockfile's registry and git packages
// with the toolchain's `rustc -vV`.
//
// - A unit of a workspace crate stays while a record of the current
//   workspace generation names it. So a version bump makes every older unit
//   unnamed, and each key's first run after it replaces its record. A unit
//   no wrapped run made (a plain `cargo`, an editor's check) is named by no
//   record and goes with the rest (#2314).
// - A dependency's unit is left alone until the dependencies' generation
//   changes. Then it stays only when a record of the new or the previous
//   generation names it, and records of older ones are deleted. A version bump
//   leaves dependencies' hashes as they were, so it removes none of them, and
//   the keys not yet rerun keep theirs for one more generation.
//
// - Of a current unit's codegen objects, the set its rlib holds or its
//   binary's debug map names stays, and the sets earlier incremental
//   compiles left go.
//
// - Of a unit's incremental sessions, only the one its last compile wrote
//   stays.
//
// - In a target directory rawr also builds into (a `rawr` directory beside
//   the profile's), rawr's runner units share the profile directory and
//   crate names with Cargo's (#1778). Each runner build records the units it
//   used in `<target>/rawr-units` while it holds `rawr/build.lock`, so the
//   prune holds that lock too and keeps every unit those records name. The
//   incremental directories rawr's runners list are left to rawr.
//
// A record no run of its key has rewritten for a day goes, so a key that
// stopped running (one test's filter, a feature set tried once) stops naming
// units and their incremental directories, which would otherwise wait for a
// version bump. A unit no current record names goes as above; a dependency's
// stays as long as the dependencies' generation is the same. The prune holds
// Cargo's locks on the profile directory, and it waits for the last of the
// wrapped runs going at once: a run that hasn't recorded yet may name
// anything.
//
// A command that names no toolchain runs on the one rawr-import itself
// would read with (`importer/src/cargo/toolchain/selection.rs`): the one
// rustup finds for the directory when that is a nightly, and otherwise the
// pinned nightly (`CHANNEL` in `importer/src/cargo/toolchain.rs`). So a
// worktree outside the checkout that rustup's directory override covers
// still builds `rawr-import-driver`, which needs a nightly's rustc-dev.
//
// In a workspace that defines a `local` profile, as rawr's does, a `build`,
// `check`, `clippy`, `test`, `run`, `doc` or `nextest` that names no profile
// builds with it (nextest's `--cargo-profile`; its `--profile` is its own), so tests and installs (scripts/install-local.sh) share
// `<target>/local` and no `<target>/debug` grows beside it. `bench` keeps
// its own profile.
//
// `scripts/cargo.mjs --hook` is a Claude Code PreToolUse hook for Bash. It
// sends a command's `cargo <subcommand>` for the subcommands above through
// this script, so sessions keep typing plain `cargo`, after any variable
// assignments and `env`, `time`, `nice` or `timeout <duration>`. The git
// hooks' Clippy runs through it too.

import { spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import { basename, dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const RECORDED = new Set(["build", "b", "check", "c", "clippy", "test", "t", "bench", "run", "r", "doc", "d", "nextest"]);
const DIRECTORIES = ["deps", ".fingerprint", "build", "examples"];
// How long a key's record stands without a run of the key.
const IDLE = 24 * 60 * 60 * 1000;
const PROFILED = new Set(["build", "b", "check", "c", "clippy", "test", "t", "run", "r", "doc", "d", "nextest"]);

function wrap(typed) {
  const args = withToolchain(typed);
  const toolchain = args[0]?.startsWith("+") ? [args[0]] : [];
  const rest = args.slice(toolchain.length);
  const separator = rest.indexOf("--");
  const given = separator < 0 ? rest : rest.slice(0, separator);
  const metadata = RECORDED.has(rest[0]) ? workspace(toolchain) : null;
  if (!metadata) {
    const { status, signal } = spawnSync("cargo", args, { stdio: "inherit" });
    exit(status, signal);
  }
  // `nextest run` is two words, and Cargo's format is its `--cargo-message-format`.
  const words = rest[0] === "nextest" ? 2 : 1;
  const flag = words === 2 ? "--cargo-message-format" : "--message-format";
  const { options, format, json } = messageFormat(given, flag);
  const state = join(targetDirectory(options, metadata.target_directory), ".rawr-builds");
  const running = join(state, "running", String(process.pid));
  fs.mkdirSync(dirname(running), { recursive: true });
  fs.writeFileSync(running, "");

  // Ctrl-C reaches Cargo too; wait for it to stop, then record what it reached.
  process.on("SIGINT", () => {});
  const tail = separator < 0 ? [] : rest.slice(separator);
  const profile = withProfile(rest[0], options, localProfile(metadata.workspace_root));
  const command = [...toolchain, ...options.slice(0, words), `${flag}=${format}`, ...profile, ...options.slice(words), ...tail];
  const cargo = spawn("cargo", command, {
    stdio: ["inherit", "pipe", "inherit"],
  });
  const messages = [];
  let line = "";
  // A line that may still become a Cargo message waits for its end; any other
  // goes out as it comes, so a test's partial line shows at once. A caller
  // that asked for JSON reads the messages too.
  const take = (text) => {
    for (const part of text.split(/(?<=\n)/)) {
      line += part;
      if (line.endsWith("\n")) {
        const message = line.startsWith('{"reason":');
        if (message) messages.push(JSON.parse(line));
        if (!message || json) process.stdout.write(line);
        line = "";
      } else if (!'{"reason":'.startsWith(line.slice(0, 10))) {
        process.stdout.write(line);
        line = "";
      }
    }
  };
  cargo.stdout.setEncoding("utf8").on("data", take);
  cargo.on("close", (status, signal) => {
    if (line) process.stdout.write(line);
    const profile = record(state, metadata, toolchain, options, messages);
    fs.rmSync(running, { force: true });
    if (profile) locked(profile, [process.execPath, fileURLToPath(import.meta.url), "--prune", state, profile]);
    exit(status, signal);
  });
}

// The options without their `flag`s (`--message-format`, or nextest's
// `--cargo-message-format`), and the format Cargo runs with: JSON on stdout, with diagnostics rendered on stderr as `human` or
// `short` would print them, or the caller's own JSON format, which it reads.
export function messageFormat(given, flag = "--message-format") {
  const options = [];
  const values = [];
  for (let at = 0; at < given.length; at += 1) {
    if (given[at] === flag) values.push(...(given[++at] ?? "").split(","));
    else if (given[at].startsWith(`${flag}=`)) values.push(...given[at].split("=")[1].split(","));
    else options.push(given[at]);
  }
  if (values.some((value) => value.startsWith("json"))) return { options, format: values.join(","), json: true };
  const short = values.includes("short") ? ",json-diagnostic-short" : "";
  return { options, format: `json-render-diagnostics${short}`, json: false };
}

// The profile options a command adds to `options`: `--profile local` for a
// subcommand that builds with a profile, in a workspace that defines `local`
// (`defined`), when the command names none. nextest names Cargo's profile
// with `--cargo-profile`.
export function withProfile(subcommand, options, defined) {
  if (!defined || !PROFILED.has(subcommand)) return [];
  const option = subcommand === "nextest" ? "--cargo-profile" : "--profile";
  const named = options.some(
    (arg) => arg === "--release" || arg === "-r" || arg === option || arg.startsWith(`${option}=`),
  );
  return named ? [] : [option, "local"];
}

// Whether the workspace at `root` defines a `local` profile.
function localProfile(root) {
  try {
    return /^\[profile\.local\]\s*$/m.test(fs.readFileSync(join(root, "Cargo.toml"), "utf8"));
  } catch {
    return false;
  }
}

// `args` with the toolchain rawr-import would pick put first, when they
// name none and rustup's own pick isn't a nightly.
function withToolchain(args) {
  if (args[0]?.startsWith("+")) return args;
  const shown = spawnSync("rustup", ["show", "active-toolchain"], { encoding: "utf8" });
  if (shown.status !== 0) return args;
  const source = fs.readFileSync(join(dirname(fileURLToPath(import.meta.url)), "../importer/src/cargo/toolchain.rs"), "utf8");
  const pinned = source.match(/^pub const CHANNEL: &str = "([^"]+)";$/m)?.[1];
  const picked = pinned && toolchainFor(shown.stdout, pinned);
  return picked ? [`+${picked}`, ...args] : args;
}

// The toolchain to name for a command rustup would run on the active one
// `rustup show active-toolchain` printed, or none to keep that one. As in
// rawr-import's selection, a toolchain only rustup's default chose names
// nothing, and a stable or beta release reads with the pinned nightly.
export function toolchainFor(active, pinned) {
  const [name = "", ...reason] = active.trim().split(/\s+/);
  const unnamed = reason.join(" ") === "(default)";
  const release = /^(?:stable|beta|\d)/.test(name);
  return unnamed || release || !name ? pinned : null;
}

function exit(status, signal) {
  if (signal) {
    process.removeAllListeners(signal);
    process.kill(process.pid, signal);
  }
  process.exit(status ?? 1);
}

// The workspace's root and target directory, or none outside a workspace.
function workspace(toolchain) {
  const found = spawnSync("cargo", [...toolchain, "metadata", "--no-deps", "--format-version", "1"], {
    encoding: "utf8",
    stdio: ["ignore", "pipe", "ignore"],
    maxBuffer: 1 << 28,
  });
  return found.status === 0 ? JSON.parse(found.stdout) : null;
}

function targetDirectory(options, configured) {
  const at = options.findIndex((arg) => arg === "--target-dir" || arg.startsWith("--target-dir="));
  if (at < 0) return configured;
  return resolve(options[at].includes("=") ? options[at].split("=")[1] : options[at + 1]);
}

const digest = (...parts) => {
  const hash = createHash("sha256");
  parts.forEach((part) => hash.update(part));
  return hash.digest("hex").slice(0, 16);
};

// The `<16 hex>` hash a Cargo output name carries after a dash, at its end
// or before an extension.
const hash = (name) => name.match(/-([0-9a-f]{16})(?:\.|$)/)?.[1];

// A unit's crate, as `importer/src/deps.rs`'s `unit_key` spells it: a
// library's file carries `lib` (`liblibc-<hash>.rlib`), its dep-info does not.
const crate = (name) => {
  const at = name.search(/-[0-9a-f]{16}(?:\.|$)/);
  if (at <= 0) return null;
  const library = /\.(rlib|rmeta|dylib|so|a)$/.test(name) && name.startsWith("lib");
  return name.slice(library ? 3 : 0, at).replaceAll("-", "_");
};

// The `<name>.<extension>` a hashed file carries with its hash taken out, as
// Cargo uplifts it, with dashes as underscores.
const unhashed = (name) => name.replace(/-[0-9a-f]{16}(?=\.|$)/, "").replaceAll("-", "_");

const entries = (directory) => {
  try {
    return fs.readdirSync(directory).map((name) => join(directory, name));
  } catch {
    return [];
  }
};
const size = (path) => fs.statSync(path, { throwIfNoEntry: false })?.size ?? -1;

// Write this build's record and return its profile directory, or none when
// the build produced no unit.
function record(state, metadata, toolchain, options, messages) {
  const root = metadata.workspace_root;
  const lock = fs.readFileSync(join(root, "Cargo.lock"), "utf8");
  const rustc = spawnSync(process.env.RUSTC ?? "rustc", [...toolchain, "-vV"], { encoding: "utf8" }).stdout ?? "";
  const dependencies = lock
    .split("\n[[package]]\n")
    .filter((block) => /^source = /m.test(block))
    .join("\n");
  const generations = { workspace: digest(lock), dependencies: digest(dependencies, rustc) };

  let profile = null;
  const units = new Set();
  // The workspace's crates are its packages' and their targets' names, so a
  // unit of one this build never reached is still judged as the workspace's.
  const crates = new Set(
    (metadata.packages ?? [])
      .flatMap((found) => [found.name, ...found.targets.map((target) => target.name)])
      .map((name) => name.replaceAll("-", "_")),
  );
  const incremental = {};
  const uplifted = [];
  for (const message of messages) {
    const paths = [...(message.filenames ?? []), message.executable, message.out_dir].filter(Boolean);
    const hashes = [];
    for (const path of paths) {
      profile ??= ancestor(path);
      const named = [basename(path), basename(dirname(path))].map(hash).filter(Boolean);
      hashes.push(...named);
      if (named.length === 0) uplifted.push(path);
    }
    hashes.forEach((found) => units.add(found));
    // A path package's crates are the workspace's: its package's name, which
    // `build` and `.fingerprint` spell, and its targets', which `deps` does.
    const { package_id, target, features } = message;
    if (!package_id?.includes("path+file:")) continue;
    const named = package_id.match(/#([^@#]+)@[^#]*$/)?.[1] ?? package_id.split("#")[0].split("/").pop();
    crates.add(named.replaceAll("-", "_"));
    if (message.reason === "compiler-artifact") {
      const name = target.name.replaceAll("-", "_");
      crates.add(name);
      const unit = hashes[0] ?? JSON.stringify([package_id, target.name, target.kind, features]);
      incremental[name] = [...new Set([...(incremental[name] ?? []), unit])];
    }
  }
  if (!profile) return null;
  // An uplifted copy's unit is the hashed file beside its original of its
  // name and its bytes: a binary's and a workspace library's messages name
  // only the copy.
  const hashed = [...entries(join(profile, "deps")), ...entries(join(profile, "examples"))].filter((path) =>
    hash(basename(path)),
  );
  for (const path of uplifted) {
    const name = unhashed(basename(path));
    const bytes = size(path);
    const candidates = hashed.filter((candidate) => unhashed(basename(candidate)) === name && size(candidate) === bytes);
    if (candidates.length === 0) continue;
    const held = fs.readFileSync(path);
    for (const candidate of candidates) {
      if (held.equals(fs.readFileSync(candidate))) units.add(hash(basename(candidate)));
    }
  }

  const finished = messages.some((message) => message.reason === "build-finished" && message.success);
  const key = JSON.stringify({
    directory: relative(root, process.cwd()),
    toolchain: toolchain[0] ?? process.env.RUSTUP_TOOLCHAIN ?? null,
    flags: ["RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "RUSTDOCFLAGS"].map((name) => process.env[name] ?? null),
    options,
  });
  const records = join(state, relative(dirname(state), profile).replaceAll("/", "+"));
  const file = join(records, `${digest(key)}.json`);
  const entry = { key, profile, ...generations, units: [...units], crates: [...crates], incremental };
  const earlier = !finished && read(file);
  if (earlier && earlier.workspace === entry.workspace) {
    entry.units = [...new Set([...earlier.units, ...entry.units])];
    entry.crates = [...new Set([...earlier.crates, ...entry.crates])];
    for (const [name, found] of Object.entries(earlier.incremental)) {
      entry.incremental[name] = [...new Set([...found, ...(entry.incremental[name] ?? [])])];
    }
  }
  fs.mkdirSync(records, { recursive: true });
  fs.writeFileSync(`${file}.${process.pid}`, JSON.stringify(entry));
  fs.renameSync(`${file}.${process.pid}`, file);
  fs.writeFileSync(join(records, "current"), JSON.stringify(generations));
  return profile;
}

// The profile directory a Cargo output lies in: the nearest directory with
// a `.fingerprint`.
function ancestor(path) {
  for (let directory = dirname(path); directory !== dirname(directory); directory = dirname(directory)) {
    if (fs.existsSync(join(directory, ".fingerprint"))) return directory;
  }
  return null;
}

function read(file) {
  try {
    return JSON.parse(fs.readFileSync(file, "utf8"));
  } catch {
    return null;
  }
}

// Run `command` holding Cargo's locks on `profile`, as a build does, in
// Cargo's order: the build directory's, then the artifact directory's two.
// rawr's build lock, which a runner build holds across its Cargo run and
// the record of what it used, comes first, as a runner build takes it.
function locked(profile, command) {
  const locks = [join(profile, "..", "rawr", "build.lock")]
    .concat([".cargo-build-lock", ".cargo-lock", ".cargo-artifact-lock"].map((name) => join(profile, name)))
    .filter((path) => fs.existsSync(path));
  const holder = `
import fcntl, subprocess, sys
at = sys.argv.index("--")
held = [open(path, "a") for path in sys.argv[1:at]]
for file in held:
    fcntl.flock(file, fcntl.LOCK_EX)
sys.exit(subprocess.call(sys.argv[at + 1:]))
`;
  spawnSync("python3", ["-I", "-c", holder, ...locks, "--", ...command], { stdio: "inherit" });
}

export function prune(state, profile) {
  for (const path of entries(join(state, "running"))) {
    try {
      process.kill(Number(basename(path)), 0);
      return; // Another wrapped run is going: the last to finish prunes.
    } catch (error) {
      if (error.code === "EPERM") return;
      fs.rmSync(path, { force: true });
    }
  }
  const records = join(state, relative(dirname(state), profile).replaceAll("/", "+"));
  const current = read(join(records, "current"));
  if (!current) return;
  const seen = read(join(records, "dependencies")) ?? [current.dependencies];
  const changed = seen[0] !== current.dependencies;
  const kept = changed ? [current.dependencies, seen[0]] : seen;
  fs.writeFileSync(join(records, "dependencies"), JSON.stringify(kept));

  // A target directory rawr builds into (`<target>/rawr` beside the profile)
  // holds rawr's runner units of the same crates (#1778). Each runner build
  // names the units it used in its record in `<target>/rawr-units`, written
  // under rawr's build lock, which this prune holds: what those name stays.
  const rawr = fs.existsSync(join(profile, "..", "rawr"));
  const runners = new Set();
  for (const file of entries(join(profile, "..", "rawr-units")).filter((path) => path.endsWith(".json"))) {
    read(file)?.named?.forEach((unit) => runners.add(unit));
  }

  const workspace = new Set();
  const dependencies = new Set();
  const crates = new Set();
  const incremental = new Map();
  for (const file of entries(records).filter((path) => path.endsWith(".json"))) {
    const entry = read(file);
    const idle = Date.now() - (fs.statSync(file, { throwIfNoEntry: false })?.mtimeMs ?? 0);
    if (!entry || !kept.includes(entry.dependencies) || idle > IDLE) {
      fs.rmSync(file, { force: true });
      continue;
    }
    entry.crates.forEach((name) => crates.add(name));
    entry.units.forEach((unit) => dependencies.add(unit));
    if (entry.workspace !== current.workspace) continue;
    entry.units.forEach((unit) => workspace.add(unit));
    for (const [name, units] of Object.entries(entry.incremental)) {
      incremental.set(name, new Set([...(incremental.get(name) ?? []), ...units]));
    }
  }
  if (workspace.size === 0) return;

  let removed = 0;
  const remove = (path) => {
    fs.rmSync(path, { recursive: true, force: true });
    removed += 1;
  };
  for (const directory of DIRECTORIES) {
    for (const path of entries(join(profile, directory))) {
      const name = basename(path);
      const found = hash(name);
      if (!found || runners.has(found)) continue;
      const stale = crates.has(crate(name)) ? !workspace.has(found) : changed && !dependencies.has(found);
      if (stale) remove(path);
    }
  }
  // Each incremental compile of a unit leaves a new set of codegen objects
  // beside its output (macOS keeps debug info in them), and the earlier sets
  // stay. The current set is the one the unit's rlib holds or its binary's
  // debug map names. A unit with one set is left as it is.
  for (const directory of ["deps", "examples"].map((name) => join(profile, name))) {
    const objects = new Map();
    for (const name of entries(directory).map((path) => basename(path))) {
      if (!name.endsWith(".rcgu.o")) continue;
      const unit = name.slice(0, name.indexOf("."));
      objects.set(unit, [...(objects.get(unit) ?? []), name]);
    }
    for (const [unit, names] of objects) {
      if (new Set(names.map((name) => name.split(".").at(-3))).size < 2) continue;
      const current = archived(join(directory, `lib${unit}.rlib`)) ?? linked(join(directory, unit));
      names.filter((name) => current && !current.has(name)).forEach((name) => remove(join(directory, name)));
    }
  }
  // An incremental directory is `<crate>-<stable crate id>`, which no message
  // names, and each version gives each unit a new one. A crate keeps its
  // newest directories, one for each unit current records give it.
  // rawr's runner lists the ones its build compiles into (D924); they are its
  // to prune.
  const listed = rawr ? rawrIncremental(join(profile, "..", "rawr")) : new Set();
  const directories = new Map();
  for (const path of entries(join(profile, "incremental"))) {
    if (listed.has(real(path))) continue;
    const name = basename(path).slice(0, basename(path).lastIndexOf("-"));
    directories.set(name, [...(directories.get(name) ?? []), { path, time: fs.statSync(path).mtimeMs }]);
  }
  for (const [name, found] of directories) {
    found.sort((a, b) => b.time - a.time);
    found.slice(incremental.get(name)?.size ?? 0).forEach(({ path }) => remove(path));
  }
  // Each compile of a unit writes a new `s-<time>-<id>[-<svh>]` session in
  // its incremental directory, and rustc leaves earlier ones (#1782). The
  // session the unit's last compile wrote is the newest; the rest go, with
  // their `.lock`s. No build runs while the prune holds Cargo's locks.
  for (const directory of entries(join(profile, "incremental"))) {
    const sessions = entries(directory)
      .filter((path) => basename(path).startsWith("s-") && !basename(path).endsWith(".lock"))
      .map((path) => ({ path, time: fs.statSync(path, { throwIfNoEntry: false })?.mtimeMs ?? 0 }))
      .sort((a, b) => b.time - a.time);
    for (const { path } of sessions.slice(1)) {
      remove(path);
      const lock = `${join(directory, basename(path).split("-").slice(0, 3).join("-"))}.lock`;
      if (!sessions[0].path.startsWith(lock.slice(0, -".lock".length))) fs.rmSync(lock, { force: true });
    }
  }
  if (removed > 0) console.error(`pruned ${removed} superseded entries from ${profile}`);
}

const real = (path) => {
  try {
    return fs.realpathSync(path);
  } catch {
    return path;
  }
};

// The directories rawr does not build into, under its own directory.
const UNLISTED = new Set(["store", "store.parts", "store.sessions", "cache", "cargo", "lowered", "parse", "shared", "crate", "bin", "formats"]);

// The incremental directories each rawr runner under `rawr` lists in its
// `runner/incremental-directories`: the project's own and each workspace
// member's under `members/`.
function rawrIncremental(rawr) {
  const listed = new Set();
  const pending = [rawr];
  while (pending.length > 0) {
    const directory = pending.pop();
    let text = null;
    try {
      text = fs.readFileSync(join(directory, "runner", "incremental-directories"), "utf8");
    } catch {}
    text?.split("\n").filter(Boolean).forEach((path) => listed.add(real(path)));
    for (const child of entries(directory)) {
      const name = basename(child);
      if (UNLISTED.has(name) || name === "runner") continue;
      if (fs.statSync(child, { throwIfNoEntry: false })?.isDirectory()) pending.push(child);
    }
  }
  return listed;
}

// Read `length` bytes of the open file `fd` at `offset`.
const bytes = (fd, offset, length) => {
  const buffer = Buffer.alloc(length);
  fs.readSync(fd, buffer, 0, length, offset);
  return buffer;
};

// Run `read` on the file at `path` opened, or give none when it can't be.
function opened(path, read) {
  let fd;
  try {
    fd = fs.openSync(path, "r");
    return read(fd);
  } catch {
    return null;
  } finally {
    if (fd !== undefined) fs.closeSync(fd);
  }
}

// The member names of the archive at `path`: BSD names (`#1/<length>`, the
// name after the header) or GNU ones (`/<offset>` into the `//` table).
function archived(path) {
  return opened(path, (fd) => {
    if (bytes(fd, 0, 8).toString("latin1") !== "!<arch>\n") return null;
    const names = new Set();
    let table = null;
    for (let offset = 8, header; (header = bytes(fd, offset, 60)).toString("latin1", 58, 60) === "`\n"; ) {
      const id = header.toString("latin1", 0, 16).trimEnd();
      const length = Number(header.toString("latin1", 48, 58).trim());
      if (id.startsWith("#1/")) {
        names.add(bytes(fd, offset + 60, Number(id.slice(3))).toString("latin1").replace(/\0+$/, ""));
      } else if (id === "//") {
        table = bytes(fd, offset + 60, length).toString("latin1");
      } else if (/^\/\d+$/.test(id) && table) {
        const start = Number(id.slice(1));
        names.add(table.slice(start, table.indexOf("/\n", start)));
      } else {
        names.add(id.replace(/\/$/, ""));
      }
      offset += 60 + length + (length % 2);
    }
    return names;
  });
}

// The object files the debug map of the 64-bit Mach-O binary at `path`
// names (its `N_OSO` symbols), by file name: a member's name when the path
// is an archive's.
function linked(path) {
  return opened(path, (fd) => {
    const header = bytes(fd, 0, 32);
    if (header.readUInt32LE(0) !== 0xfeedfacf) return null;
    const commands = bytes(fd, 32, header.readUInt32LE(20));
    for (let at = 0, count = 0; count < header.readUInt32LE(16); count += 1) {
      if (commands.readUInt32LE(at) === 0x2) {
        const symbols = bytes(fd, commands.readUInt32LE(at + 8), commands.readUInt32LE(at + 12) * 16);
        const strings = bytes(fd, commands.readUInt32LE(at + 16), commands.readUInt32LE(at + 20));
        const names = new Set();
        for (let symbol = 0; symbol < symbols.length; symbol += 16) {
          if (symbols[symbol + 4] !== 0x66) continue;
          const start = symbols.readUInt32LE(symbol);
          const name = strings.toString("utf8", start, strings.indexOf(0, start));
          names.add(name.match(/\(([^)]+)\)$/)?.[1] ?? basename(name));
        }
        return names;
      }
      at += commands.readUInt32LE(at + 4);
    }
    return null;
  });
}

// `command` with each `cargo` that starts a command (in a `( )` or `{ }`
// group too), after any variable
// assignments and `env`, `time`, `nice` or `timeout <duration>`, and runs a
// recorded subcommand running `script` instead.
export function rewrite(command, script) {
  const quoted = script.replaceAll("'", "'\\''");
  const subcommands = [...RECORDED].join("|");
  const prefix = "(?:[A-Za-z_][A-Za-z0-9_]*=\\S*|env|time|nice|timeout(?:\\s+-\\S+)*\\s+\\d\\S*)\\s+";
  const pattern = new RegExp(
    `(^|[;&|({\\n]\\s*|\\bthen\\s+|\\bdo\\s+)((?:${prefix})*)cargo((?:\\s+\\+\\S+)?\\s+(?:${subcommands})(?=\\s|$|[;&|)]))`,
    "g",
  );
  return command.replace(pattern, `$1$2'${quoted}'$3`);
}

// Rewrite the Bash command of the PreToolUse event on stdin.
function hook() {
  const event = JSON.parse(fs.readFileSync(0, "utf8"));
  const command = event.tool_input?.command ?? "";
  const rewritten = rewrite(command, fileURLToPath(import.meta.url));
  if (rewritten === command) return;
  const updatedInput = { ...event.tool_input, command: rewritten };
  console.log(JSON.stringify({ hookSpecificOutput: { hookEventName: "PreToolUse", updatedInput } }));
}

// Imported (by its tests), it only defines.
const main = process.argv[1] && real(process.argv[1]) === real(fileURLToPath(import.meta.url));
if (main && process.argv[2] === "--hook") {
  hook();
} else if (main && process.argv[2] === "--prune") {
  prune(...process.argv.slice(3));
} else if (main) {
  wrap(process.argv.slice(2));
}
