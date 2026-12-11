// node --test scripts/cargo.test.mjs
//
// The prune of scripts/cargo.mjs over a fake target directory, and the
// rewrites that send cargo through it.

import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import { join } from "node:path";
import test from "node:test";

import { messageFormat, prune, rewrite, toolchainFor, withProfile } from "./cargo.mjs";

const WORKSPACE = "aaaaaaaaaaaaaaaa";
const DEPENDENCIES = "bbbbbbbbbbbbbbbb";

// A target directory whose `debug` profile holds `units`, each a crate and a
// hash with a library, a dep-info file and a fingerprint, and whose records
// are `records`, each naming hashes of the current generations.
function target(units, records, { rawr = false, runners = [] } = {}) {
  const root = fs.mkdtempSync(join(os.tmpdir(), "cargo-prune-"));
  const profile = join(root, "debug");
  for (const directory of ["deps", ".fingerprint", "build", "examples", "incremental"]) {
    fs.mkdirSync(join(profile, directory), { recursive: true });
  }
  for (const [name, hash] of units) {
    fs.writeFileSync(join(profile, "deps", `lib${name}-${hash}.rlib`), "");
    fs.writeFileSync(join(profile, "deps", `${name}-${hash}.d`), "");
    fs.mkdirSync(join(profile, ".fingerprint", `${name.replaceAll("_", "-")}-${hash}`));
  }
  const state = join(root, ".rawr-builds");
  const directory = join(state, "debug");
  fs.mkdirSync(directory, { recursive: true });
  records.forEach((units, at) => {
    const entry = { key: String(at), workspace: WORKSPACE, dependencies: DEPENDENCIES, units, crates: ["rawr", "rawr_gui"], incremental: {} };
    fs.writeFileSync(join(directory, `${at}.json`), JSON.stringify(entry));
  });
  fs.writeFileSync(join(directory, "current"), JSON.stringify({ workspace: WORKSPACE, dependencies: DEPENDENCIES }));
  if (rawr) {
    fs.mkdirSync(join(root, "rawr"));
    fs.mkdirSync(join(root, "rawr-units"));
    const record = { version: 2, workspace: root, named: runners, made: runners };
    fs.writeFileSync(join(root, "rawr-units", "runner.json"), JSON.stringify(record));
  }
  return { root, state, profile };
}

const left = (profile) => fs.readdirSync(join(profile, "deps")).sort();

test("a workspace unit no current record names goes; named ones and dependencies stay", () => {
  const units = [
    ["rawr", "1111111111111111"],
    ["rawr", "2222222222222222"],
    ["rawr_gui", "3333333333333333"],
    ["libc", "4444444444444444"],
  ];
  const { root, state, profile } = target(units, [["1111111111111111", "4444444444444444"]]);
  prune(state, profile);
  assert.deepEqual(left(profile), [
    "libc-4444444444444444.d",
    "liblibc-4444444444444444.rlib",
    "librawr-1111111111111111.rlib",
    "rawr-1111111111111111.d",
  ]);
  assert.deepEqual(fs.readdirSync(join(profile, ".fingerprint")).sort(), ["libc-4444444444444444", "rawr-1111111111111111"]);
  fs.rmSync(root, { recursive: true });
});

// A target rawr also builds into used to keep every unit no wrapped run had
// recorded, so a plain cargo's builds of the workspace's crates stayed for
// good (#2314).
test("beside rawr's directory, a plain cargo's superseded units go and the runner's stay", () => {
  const units = [
    ["rawr", "1111111111111111"],
    ["rawr", "2222222222222222"],
    ["rawr", "5555555555555555"],
    ["rawr_gui", "3333333333333333"],
  ];
  const { root, state, profile } = target(units, [["1111111111111111"]], {
    rawr: true,
    runners: ["5555555555555555"],
  });
  prune(state, profile);
  assert.deepEqual(left(profile), [
    "librawr-1111111111111111.rlib",
    "librawr-5555555555555555.rlib",
    "rawr-1111111111111111.d",
    "rawr-5555555555555555.d",
  ]);
  fs.rmSync(root, { recursive: true });
});

test("a newer build of a key supersedes the units its earlier record named", () => {
  const units = [
    ["rawr", "1111111111111111"],
    ["rawr", "2222222222222222"],
  ];
  const { root, state, profile } = target(units, [["1111111111111111"]], { rawr: true });
  prune(state, profile);
  assert.deepEqual(left(profile), ["librawr-1111111111111111.rlib", "rawr-1111111111111111.d"]);
  // The key's next run names the new unit only.
  fs.writeFileSync(join(profile, "deps", "librawr-2222222222222222.rlib"), "");
  const file = join(state, "debug", "0.json");
  const entry = JSON.parse(fs.readFileSync(file, "utf8"));
  fs.writeFileSync(file, JSON.stringify({ ...entry, units: ["2222222222222222"] }));
  prune(state, profile);
  assert.deepEqual(left(profile), ["librawr-2222222222222222.rlib"]);
  fs.rmSync(root, { recursive: true });
});

// With no version bump, records of keys that stopped running named their
// units, and each crate's incremental directories, for good.
test("a key no run has recorded for a day stops naming its units", () => {
  const units = [
    ["rawr", "1111111111111111"],
    ["rawr", "2222222222222222"],
  ];
  const { root, state, profile } = target(units, [["1111111111111111"], ["2222222222222222"]]);
  const idle = new Date(Date.now() - 2 * 24 * 60 * 60 * 1000);
  fs.utimesSync(join(state, "debug", "1.json"), idle, idle);
  prune(state, profile);
  assert.deepEqual(left(profile), ["librawr-1111111111111111.rlib", "rawr-1111111111111111.d"]);
  assert.ok(!fs.existsSync(join(state, "debug", "1.json")));
  fs.rmSync(root, { recursive: true });
});

test("a human or short message format runs as JSON with diagnostics rendered alike", () => {
  assert.deepEqual(messageFormat(["build", "-q"]), {
    options: ["build", "-q"],
    format: "json-render-diagnostics",
    json: false,
  });
  assert.deepEqual(messageFormat(["build", "--message-format=short", "-p", "rawr"]), {
    options: ["build", "-p", "rawr"],
    format: "json-render-diagnostics,json-diagnostic-short",
    json: false,
  });
  assert.deepEqual(messageFormat(["check", "--message-format", "json-diagnostic-rendered-ansi"]), {
    options: ["check"],
    format: "json-diagnostic-rendered-ansi",
    json: true,
  });
});

test("cargo after a prefix command runs the wrapper", () => {
  const script = "/w/cargo.mjs";
  assert.equal(rewrite("timeout 900 cargo test -q", script), "timeout 900 '/w/cargo.mjs' test -q");
  assert.equal(rewrite("cd x && time cargo build", script), "cd x && time '/w/cargo.mjs' build");
  assert.equal(
    rewrite("{ RUST_LOG=1 cargo +nightly clippy; }", script),
    "{ RUST_LOG=1 '/w/cargo.mjs' +nightly clippy; }",
  );
  assert.equal(rewrite("cargo fmt --all", script), "cargo fmt --all");
  assert.equal(rewrite("echo cargo test", script), "echo cargo test");
});

test("a command that names no nightly runs on the pinned one", () => {
  const pinned = "nightly-2026-07-11";
  assert.equal(toolchainFor("stable-aarch64-apple-darwin (default)\n", pinned), pinned);
  assert.equal(toolchainFor("nightly-2026-09-01-aarch64-apple-darwin (default)\n", pinned), pinned);
  assert.equal(toolchainFor("beta-x86_64-unknown-linux-gnu (overridden by environment variable RUSTUP_TOOLCHAIN)\n", pinned), pinned);
  assert.equal(toolchainFor("nightly-2026-09-01-aarch64-apple-darwin (directory override for '/w')\n", pinned), null);
  assert.equal(toolchainFor("nightly (overridden by '/w/rust-toolchain.toml')\n", pinned), null);
});

test("a build that names no profile builds with local where the workspace defines it", () => {
  assert.deepEqual(withProfile("test", ["test", "-p", "rawr-lower"], true), ["--profile", "local"]);
  assert.deepEqual(withProfile("clippy", ["clippy", "--workspace"], true), ["--profile", "local"]);
  assert.deepEqual(withProfile("test", ["test", "--release"], true), []);
  assert.deepEqual(withProfile("build", ["build", "--profile", "dev"], true), []);
  assert.deepEqual(withProfile("run", ["run", "--profile=release"], true), []);
  assert.deepEqual(withProfile("bench", ["bench"], true), []);
  assert.deepEqual(withProfile("test", ["test"], false), []);
});

test("nextest builds with local through its own Cargo options", () => {
  assert.deepEqual(withProfile("nextest", ["nextest", "run", "--profile", "ci"], true), ["--cargo-profile", "local"]);
  assert.deepEqual(withProfile("nextest", ["nextest", "run", "--cargo-profile", "dev"], true), []);
  assert.deepEqual(messageFormat(["nextest", "run", "--message-format", "libtest-json"], "--cargo-message-format"), {
    options: ["nextest", "run", "--message-format", "libtest-json"],
    format: "json-render-diagnostics",
    json: false,
  });
  assert.equal(
    rewrite("cargo nextest run --fail-fast", "/w/cargo.mjs"),
    "'/w/cargo.mjs' nextest run --fail-fast",
  );
});
