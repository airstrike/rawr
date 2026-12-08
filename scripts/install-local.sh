#!/bin/sh
# Installs rawr, cargo-rawr, rawr-gui, rawr-import and rawr-import-driver from this
# checkout into ~/.cargo/bin with the fast `local` profile, then builds
# rawr's runtime for the toolchain (`rawr cache warm`), incrementally. The
# two cargo calls share target/local, so dependencies compile once; the driver's call is
# separate so its `serde_json/unbounded_depth` doesn't reach rawr-cli. Both go
# through scripts/cargo.mjs, which records the units each names and removes
# from target/local what neither does: each version gives the workspace's
# crates new hashes, and nothing else removes the old ones (#1731, #1732).
set -eu
repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo"
bin="${CARGO_HOME:-$HOME/.cargo}/bin"
node scripts/cargo.mjs build --profile local --locked -q -p rawr-cli -p rawr-gui -p rawr-import-cli
node scripts/cargo.mjs build --profile local --locked -q \
  -p rawr-import-driver --features rustc-driver
for name in rawr cargo-rawr rawr-gui rawr-import rawr-import-driver; do
  cp "target/local/$name" "$bin/$name.new"
  mv "$bin/$name.new" "$bin/$name"
done
echo "installed $(git rev-parse --short HEAD)"
# A development machine builds rawr's runtime incrementally, so a rawr edit
# rebuilds only what it dirties. Cargo merges this config over the runtime's
# fixed profile, and the runtime's base key covers it (D1184.1). The home is
# the one rawr reads: RAWR_RUNTIME_HOME, else RAWR_HOME, else the Cargo
# home's `rawr`.
if [ -n "${RAWR_RUNTIME_HOME:-}" ]; then
  runtime_home="$RAWR_RUNTIME_HOME"
elif [ -n "${RAWR_HOME:-}" ]; then
  runtime_home="$RAWR_HOME"
else
  runtime_home="${CARGO_HOME:-$HOME/.cargo}/rawr"
fi
mkdir -p "$runtime_home/runtime-builds/.cargo"
printf '[profile.dev]\nincremental = true\n' \
  >"$runtime_home/runtime-builds/.cargo/config.toml"
# A project outside this checkout builds with rustup's default toolchain,
# while this checkout pins the extraction nightly, and the runtime is keyed
# by rustc (D1184). Warm the default first, from the home directory where no
# override applies, so a user's first run doesn't build it; then this
# checkout's, for the tests run here.
(cd "$HOME" && "$bin/rawr" cache warm)
"$bin/rawr" cache warm
